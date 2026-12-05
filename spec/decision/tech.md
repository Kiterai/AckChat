# 使用技術

## 確定済み

- Rust(サーババックエンド)
- Vue(フロントエンド)
- Docker Compose(サーバコンテナ化)
- PostgreSQL(データベース)

### チャットのバックエンド実装

- OpenAI API互換モデルによるチャット
    - Responses APIを使用、Chat Completions APIについては使用しない
- モデル取得
    - OpenAI OAuth: /models エンドポイントを使用
        - モデルID: "id"
        - モデル表示名: "display_name"
    - OpenAI API互換: /models エンドポイントを使用
        - モデルID: "id"
        - モデル表示名: "id"
    - Anthropic API: /v1/models エンドポイントを使用
        - モデルID: "id"
        - モデル表示名: "display_name"

## 未決定

- サーバ側Webフレームワーク
- ベクトル検索用エンジン/モデル
