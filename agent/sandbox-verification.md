# 隔離環境の結合検証

Linux コンテナを実行できる Docker Engine を用意し、リポジトリルートから空の Compose プロジェクトで実行する。Docker ソケットのパスとグループは `README.md` の設定を使う。テスト側からもソケット経由で対象コンテナの設定と状態を参照する。

```sh
docker compose -p ackchat-sandbox-e2e -f docker-compose.yml -f docker-compose.sandbox.yml -f tests/compose/docker-compose.verify.yml -f tests/compose/docker-compose.sandbox.verify.yml up --build --abort-on-container-exit --exit-code-from verify db app verify
docker compose -p ackchat-sandbox-e2e -f docker-compose.yml -f docker-compose.sandbox.yml -f tests/compose/docker-compose.verify.yml -f tests/compose/docker-compose.sandbox.verify.yml --profile verify down --volumes
```

`tests/sandbox.mjs` はモデル接続を模擬し、実際の隔離コンテナで Python とファイルツールを動かす。上限を 1 コンテナにして待機・再開と応答間のファイル分離を確認する。停止・失敗・正常終了の場合の破棄、履歴とストリームからの成果物参照、ダウンロード、会話削除時の成果物削除も確認する。

ファイル保存の検証では、Python が `Path.resolve()` で返した絶対パスと、作業領域からの相対パスをモデルから渡し、両方の成果物をダウンロードする。`..` を含むパスは保存されないことも確認する。

起動失敗を調べるときは、失敗時刻の `app` ログで `workspace Docker info`（実行環境の確認）と `workspace Docker start`（作業コンテナの作成・起動）を区別する。`docker info` が 5 秒でタイムアウトした場合は 10 秒の猶予で一度再試行する。`docker run` はタイムアウトしてもコンテナが作成されている可能性があるため、再試行せず既存の削除処理に進む。
