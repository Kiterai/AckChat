# 使用技術

## 確定済み

- Rust(サーババックエンド)
- Vue(フロントエンド)
- Docker Compose(サーバコンテナ化)
- PostgreSQL(データベース)

### チャットのバックエンド実装

- OpenAI API互換モデルによるチャット
    - Responses APIを使用
    - Responses APIで404が返却された場合、フォールバックとしてChat Completions APIを使用
- モデル取得
    - OpenAI OAuth: /models エンドポイントを使用
        - モデルID: "id"
        - モデル表示名: "display_name"
        - エフォート: [公式ドキュメント](https://developers.openai.com/api/docs/guides/reasoning?api-mode=responses&site_locale=en#reasoning-effort)に基づく。noneはDefaultとして扱う。
    - OpenAI API互換: /models エンドポイントを使用
        - モデルID: "id"
        - モデル表示名: "id"
        - エフォート: [公式ドキュメント](https://developers.openai.com/api/docs/guides/reasoning?api-mode=responses&site_locale=en#reasoning-effort)に基づく。noneはDefaultとして扱う。OpenAI公式ではない互換APIの場合、Defaultのみ。
    - Anthropic API: /v1/models エンドポイントを使用
        - モデルID: "id"
        - モデル表示名: "display_name"
        - エフォート: "capabilities.effort"

## 未決定

- サーバ側Webフレームワーク
- ベクトル検索用エンジン/モデル
