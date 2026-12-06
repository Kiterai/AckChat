# AckChat

AckChat は、複数の AI モデルとの会話を手元の PostgreSQL に保存するセルフホスト型チャットです。過去の発言から別の会話に分岐でき、元の会話も残ります。保存した履歴は完全一致・あいまい・ベクトル検索で探せます。

## サーバのセットアップ

Docker Engine または Docker Desktop と、Docker Compose v2 が必要です。

リポジトリのルートで `.env` を作成し、初期ユーザのメールアドレスとパスワードを指定します。

```dotenv
USER_EMAIL=you@example.com
USER_PASSWORD=replace-with-a-long-password
```

```sh
docker compose up -d --build
```

同じコンピューターで [http://localhost:8080](http://localhost:8080) を開き、設定した資格情報でログインします。初期ユーザは最初の起動時に作成されます。作成後の変更は画面の「ユーザ設定」で行います。

ベクトル検索は Compose 内の `embeddings` サービスで `multilingual-e5-small` をCPU実行します。初回起動時にモデルをダウンロードしますが、履歴本文・検索語の処理はローカルで行います。既存の PostgreSQL ボリュームには、起動時に `pgvector` を有効化するマイグレーションが適用されます。既存履歴や新着メッセージはバックグラウンドで順次処理され、処理済みのメッセージから検索結果に出ます。ARM64 ホストでは `embeddings` のイメージを `ghcr.io/huggingface/text-embeddings-inference:cpu-arm64-1.9` に変更してください。

OpenAI 以外の Responses API 互換サーバを使うときは、設定画面に入力する base URL を `.env` の `ALLOWED_API_BASES` にカンマ区切りで指定してください。既定値は `https://api.openai.com/v1` です。チャットフォルダの作成日に使うタイムゾーンは `TZ` で指定できます（既定値は `UTC`）。

### ChatGPT プランでモデルを使う

1. `docker compose up -d --build` の後、AckChat が動いている端末で [http://127.0.0.1:8080](http://127.0.0.1:8080) を開き、いつもの AckChat アカウントでログインします。`.env` の `PORT` を変えた場合はそのポートを使います。OAuth コールバックのため、この操作では `localhost` ではなく `127.0.0.1` が必要です。Docker を使わずにポートを変える場合は `CHATGPT_LOOPBACK_PORT` もブラウザからアクセスするポートに合わせてください。
2. 「設定」→「モデルプロバイダ」→「Sign in with ChatGPT」で、ChatGPT アカウントを選び、プランの利用を許可します。OpenAI の API キーやクライアントシークレットは不要です。
3. AckChat に戻ったら、チャットで API エージェントと `OpenAI (OAuth)` のモデルを選んで送信します。利用状況は [ChatGPT 設定](https://chatgpt.com/settings/usage) で確認できます。

接続ごとのログアウト・再ログインはモデルプロバイダ設定から行えます。接続設定と暗号化された資格情報はローカルの PostgreSQL に保存されます。接続を再起動後も使うには、データベースと `APP_KEY_FILE` の両方を保持してください。

### Python実行・ファイル操作

通常の `docker compose up -d --build` で AckChat サーバーに Docker ソケットが接続されます。Python実行には、CPU・メモリ・スワップ・PID の制限を適用できる Linux コンテナ用の Docker Engine が必要です。

Docker ホストのソケットが `/var/run/docker.sock` 以外にある場合は、起動前に `.env` の `ACKCHAT_DOCKER_SOCKET` を設定します。ソケットの GID は起動時に自動で取得します。明示的に指定する場合は `ACKCHAT_DOCKER_GID` を設定してください。ソケットにアクセスできる AckChat サーバーは、その Docker Engine を管理できます。エージェントの隔離コンテナにはソケットやホストのディレクトリはマウントされません。

設定のエージェント定義で「Python実行」を有効にすると、エージェントは応答中に Python とファイル操作を利用できます。対応モデルは作業領域の画像・PDFも読み込めます。一時作業領域は応答の終了時に破棄されます。「ファイル保存」で添付した成果物（1 ファイルあたり最大 8 MiB）は、応答のファイルカードからダウンロードできます。

| `.env` の環境変数 | 既定値 |
| --- | --- |
| `ACKCHAT_SANDBOX_CPUS` | 1 コア |
| `ACKCHAT_SANDBOX_MEMORY_MB` | 512 MB |
| `ACKCHAT_SANDBOX_STORAGE_MB` | 2000 MB |
| `ACKCHAT_SANDBOX_PIDS` | 8（プロセスとスレッドの合計） |
| `ACKCHAT_SANDBOX_CONCURRENCY` | 4（空きが出るまで待機） |
| `ACKCHAT_SANDBOX_IMAGE` | `python:3.13-slim-bookworm`（初回に取得。Python 3.13 以降が必要） |

一時ストレージはメモリ上にあり、その使用量はコンテナのメモリ上限にも含まれます。

作業コンテナを起動できない場合は、`docker compose logs --tail=100 app` の `workspace Docker info` または `workspace Docker start` を確認してください。Docker に接続できない場合は、Docker Engine が稼働しているか、ソケットのパスと GID の指定が実際の環境に合っているかを確認してください。制限を適用できない場合は、エラーに表示された制限をサポートする Linux コンテナ用の Docker Engine が必要です。コンテナ起動がタイムアウトした場合は、同じ Docker Engine で作業用イメージを事前に取得すると、初回の取得待ちを避けられます（既定イメージなら `docker pull python:3.13-slim-bookworm`）。

### その他の設定

エージェントの1応答ごとに、AckChat が実行するツールの同時実行数と累計実行数を `.env` で指定できます。モデル組み込みのツールは対象外です。

| `.env` の環境変数 | 既定値 |
| --- | --- |
| `ACKCHAT_TOOL_CALL_CONCURRENCY` | 8（正の整数。空きが出るまで待機） |
| `ACKCHAT_TOOL_CALL_LIMIT` | 0（無制限。正の整数を指定すると、累計上限を超える呼び出しの組は実行せず、応答がエラーで終了） |

外部サービスでエージェントに Web 検索を使わせる場合は、設定画面の「Web検索サービス接続設定」で API キーを登録し、エージェント定義で「Web検索」を有効にして提供元を選びます。従来 `.env` に指定していた検索用の API キーも、設定画面から登録し直してください。「モデル組み込み」には検索サービスの API キーは不要ですが、モデル接続先が組み込み Web 検索に対応している必要があります。

別の端末から使う場合は TLS を終端するリバースプロキシを構成し、`COOKIE_SECURE=true` を設定してください。同じホスト上のプロキシであれば Compose の公開先は既定のループバックのままで利用できます。
