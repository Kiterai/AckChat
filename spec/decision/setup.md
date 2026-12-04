# アプリのセットアップ

## Docker Compose

- リポジトリ内にdocker-compose.ymlを配置
- クリーンなリポジトリの状態から`docker compose up -d --build`でセットアップ可能
- .envファイルを設置することで初期設定が可能
    - `USER_EMAIL`: 初期ユーザメールアドレス
    - `USER_PASSWORD`: 初期ユーザパスワード
