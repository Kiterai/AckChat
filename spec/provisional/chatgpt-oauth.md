# ChatGPT プラン接続

- AckChat のユーザ認証とは別に、モデルプロバイダ設定で [OpenAI の OSS 向けフロー](https://developers.openai.com/siwc/token-sharing-open-source/sign-in)を使う。接続開始は `http://127.0.0.1:<公開ポート>` に限り、コールバックは `/auth/callback` とする。
- AckChat インスタンスのホスト ID と、アカウント・ワークスペースごとの発行済みクライアント ID を保持する。トークンは PostgreSQL に暗号化して保存し、ログアウト後も再ログイン用に登録情報を保持する。
- `chatgpt.tokens.use.direct` がない登録はモデル利用を無効にする。API キーへの自動切り替えは行わない。
- ChatGPT プラン向け `/models` の [公式レスポンス](https://developers.openai.com/siwc/token-sharing-open-source/models-and-inference)に合わせ、`models[].visibility` が `list` の項目だけを選択肢とする。`spec/decision/tech.md` で「モデル ID」としている値には `slug` を使い、表示名は `display_name` とする。
