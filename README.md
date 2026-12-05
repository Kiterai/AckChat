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

外部サービスでエージェントに Web 検索を使わせる場合は、`.env` に選んだサービスの API キーを指定してください。

| Web 検索の提供元 | 環境変数 |
| --- | --- |
| Tavily | `TAVILY_API_KEY` |
| Exa | `EXA_API_KEY` |
| FireCrawl | `FIRECRAWL_API_KEY` |
| Brave Search | `BRAVE_SEARCH_API_KEY` |

設定を変更したら `docker compose up -d` で再反映し、対象のエージェント定義で「Web検索」を有効にして提供元を選びます。「モデル組み込み」には検索サービスの API キーは不要ですが、モデル接続先が組み込み Web 検索に対応している必要があります。

別の端末から使う場合は TLS を終端するリバースプロキシを構成し、`COOKIE_SECURE=true` を設定してください。同じホスト上のプロキシであれば Compose の公開先は既定のループバックのままで利用できます。
