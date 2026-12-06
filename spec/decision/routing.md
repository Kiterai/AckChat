# ルーティング

各画面のルーティングを規定する。

## メイン画面

- `/`: 新規セッション
    - ページタイトル: "AckChat - 新規チャット"
- `/chat/{id}`: 既存セッション
    - ページタイトル: "AckChat - [セッションタイトル]"
- `/chat/{id}/{msg-id}`: 既存セッションの特定のメッセージ
    - ページタイトル: "AckChat - [セッションタイトル]"

## 設定画面ポップアップ

- `/settings`: 設定画面
- `/settings/agents`: エージェント設定
- `/settings/model-provider`: モデル接続設定
- `/settings/cli-agents`: エージェント接続設定
- `/settings/account`: ユーザ設定

ページタイトル: "AckChat - 設定"
