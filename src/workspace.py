"""Operations run inside the disposable container, with /work as the working directory."""

import base64
import difflib
import json
import os
from pathlib import Path, PurePosixPath
import re
import stat
import subprocess
import sys
import tempfile


WORK_DIR = "/work"
ROOT = Path(WORK_DIR)
TEXT_LIMIT = 32_768
FILE_LIMIT = 8 * 1024 * 1024
MEDIA_LIMIT = 1024 * 1024
RESULT_LIMIT = 100


def relative(value, *, allow_workspace_absolute=False):
    if not isinstance(value, str) or not value or len(value) > 1024:
        raise ValueError("Provide a workspace path (at most 1024 characters)")
    path = PurePosixPath(value)
    if allow_workspace_absolute and path.is_relative_to(WORK_DIR):
        path = path.relative_to(WORK_DIR)
    if path.is_absolute() or ".." in path.parts:
        raise ValueError("The path must stay inside the workspace")
    return path


def workspace_path(relative_path):
    path = ROOT / relative_path
    if not path.resolve().is_relative_to(ROOT):
        raise ValueError("The path must stay inside the workspace")
    return path


def regular_file(path, limit):
    # Never block opening a FIFO or read a device created by a program.
    with os.fdopen(os.open(path, os.O_RDONLY | os.O_NONBLOCK), "rb") as file:
        if not stat.S_ISREG(os.fstat(file.fileno()).st_mode):
            raise ValueError("The path must be a regular file")
        data = file.read(limit + 1)
    if len(data) > limit:
        raise ValueError(f"File exceeds the {limit}-byte tool limit")
    return data


def text_file(path):
    return regular_file(path, TEXT_LIMIT).decode("utf-8")


def edit(path, args):
    action = args["action"]
    before = ""
    after = ""
    if action == "mkdir":
        path.mkdir(parents=True, exist_ok=True)
        return {"diff": f"+++ {args['path']}/"}
    if path == ROOT:
        raise ValueError("Cannot edit the workspace root")
    if action == "delete" and path.is_dir() and not path.is_symlink():
        path.rmdir()
        return {"diff": f"--- {args['path']}/"}
    if action == "delete" and path.is_symlink():
        path.unlink()
        return {"diff": f"--- {args['path']} (symbolic link)"}
    if path.exists():
        try:
            before = text_file(path)
        except (UnicodeError, ValueError):
            if action != "delete" or not path.is_file():
                raise
            before = "[Binary or oversized file]\n"
    if action == "delete":
        path.unlink()
    elif action in ("write", "replace"):
        after = args["text"]
        if action == "replace":
            old = args["old"]
            if not old or before.count(old) != 1:
                raise ValueError("The old text must occur exactly once")
            after = before.replace(old, after, 1)
        data = after.encode("utf-8")
        if len(data) > TEXT_LIMIT:
            raise ValueError(f"Edited text exceeds {TEXT_LIMIT} bytes")
        fd, temporary = tempfile.mkstemp(dir=path.parent)
        try:
            with os.fdopen(fd, "wb") as file:
                file.write(data)
            os.replace(temporary, path)
        finally:
            Path(temporary).unlink(missing_ok=True)
    else:
        raise ValueError("Unknown edit action")
    name = args["path"]
    diff = difflib.unified_diff(before.splitlines(True), after.splitlines(True),
                                f"a/{name}", f"b/{name}")
    return {"diff": "".join(line if line.endswith("\n") else line + "\n\\ No newline at end of file\n"
                            for line in diff)}


def run_python(code):
    if not isinstance(code, str) or len(code.encode("utf-8")) > TEXT_LIMIT:
        raise ValueError(f"Python script exceeds {TEXT_LIMIT} bytes")
    with subprocess.Popen([sys.executable, "-B", "-u", "-c", code],
                          stdin=subprocess.DEVNULL, stdout=subprocess.PIPE,
                          stderr=subprocess.STDOUT) as child:
        output = child.stdout.read(TEXT_LIMIT + 1)
        truncated = len(output) > TEXT_LIMIT
        if truncated:
            child.kill()
        return {"output": output[:TEXT_LIMIT].decode("utf-8", errors="replace"),
                "exit_code": child.wait(), "truncated": truncated}


def search_paths(pattern):
    matches = []
    pattern = relative(pattern).as_posix()
    for directory, folders, files in os.walk(ROOT):
        base = Path(directory)
        folders.sort()
        for name in sorted(folders + files):
            path = base / name
            rel = path.relative_to(ROOT)
            if rel.full_match(pattern) and path.resolve().is_relative_to(ROOT):
                if len(matches) == RESULT_LIMIT:
                    return {"paths": matches, "truncated": True}
                matches.append(rel.as_posix())
    return {"paths": matches, "truncated": False}


def operation(name, args):
    if name == "python_run":
        return run_python(args["code"])
    if name == "file_glob":
        return search_paths(args["path"])
    path = workspace_path(relative(args["path"], allow_workspace_absolute=name == "file_save"))
    if name == "file_edit":
        return edit(path, args)
    if name == "file_save":
        return {"name": path.name, "data": base64.b64encode(regular_file(path, FILE_LIMIT)).decode()}
    if name == "file_read" and args.get("format") == "pdf":
        data = regular_file(path, MEDIA_LIMIT)
        if not data.startswith(b"%PDF-"):
            raise ValueError("The file is not a PDF")
        return {"media": base64.b64encode(data).decode(), "media_type": "application/pdf"}
    if name == "file_read" and args.get("format") == "image":
        data = regular_file(path, MEDIA_LIMIT)
        if data.startswith(b"\x89PNG\r\n\x1a\n"):
            media_type = "image/png"
        elif data.startswith(b"\xff\xd8\xff"):
            media_type = "image/jpeg"
        elif data.startswith((b"GIF87a", b"GIF89a")):
            media_type = "image/gif"
        elif data.startswith(b"RIFF") and data[8:12] == b"WEBP":
            media_type = "image/webp"
        else:
            raise ValueError("Supported image formats are PNG, JPEG, GIF and WebP")
        return {"media": base64.b64encode(data).decode(), "media_type": media_type}
    if name == "file_read":
        return {"text": text_file(path)}
    if name == "file_grep":
        pattern = re.compile(args["pattern"])
        matches = [{"line": number, "text": line[:1000]}
                   for number, line in enumerate(text_file(path).splitlines(), 1)
                   if pattern.search(line)]
        return {"matches": matches[:RESULT_LIMIT], "truncated": len(matches) > RESULT_LIMIT}
    raise ValueError("Unknown workspace tool")


try:
    result = operation(sys.argv[1], json.load(sys.stdin))
except (OSError, ValueError, TypeError, KeyError, RuntimeError, re.error) as error:
    result = {"error": str(error)}
print(json.dumps(result, ensure_ascii=True))
