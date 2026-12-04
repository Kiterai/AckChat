# アーキテクチャ

## 構造

- `web/`：Vue のチャット・設定 UI。HTTP API でデータを取得し、回答の進捗は SSE で購読します。
- `src/`：Rust の HTTP サーバ。認証後に設定・フォルダ・会話・検索にアクセスできます。会話は保存済みの親ターンをたどって組み立て、モデル API のストリームを PostgreSQL に保存します。検索は保存済みの各ユーザ発言・回答を個別に照合します。
- `migrations/`：起動時に適用する PostgreSQL マイグレーション。
- `docker-compose.yml`：アプリと PostgreSQL を起動します。DB とモデル接続の暗号鍵は別の名前付きボリュームに保存します。アプリが Vue のビルド結果と API を同じオリジンで提供します。

## 主な依存関係

- サーバ：Axum、Tokio、Tower HTTP、SQLx、Reqwest、Serde、Argon2、ChaCha20Poly1305、SHA-2、Unicode Normalization、UUID。
- フロントエンド：Vue 3、Vite、Node.js 24。
- 配備：Docker Compose v2、PostgreSQL 17。
- モデル：OpenAI Responses API 互換または Anthropic Messages API。
