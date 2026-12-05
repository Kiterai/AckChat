# ルーティング

各画面のルーティングを規定する。

## メイン画面

- `/`: 新規セッション
- `/chat/{id}`: 既存セッション
- `/chat/{id}/{msg-id}`: 既存セッションの特定のメッセージ

## 設定画面ポップアップ

- `/settings`: 設定画面
- `/settings/agents`: エージェント設定
- `/settings/model-provider`: モデル接続設定
- `/settings/cli-agents`: エージェント接続設定
- `/settings/account`: ユーザ設定
