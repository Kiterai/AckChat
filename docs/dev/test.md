# テスト手順

## Docker Compose での自動検証

以下は新規の `ackchat-verify` プロジェクトで実行します。検証用の PostgreSQL と模擬 Responses API をコンテナ内で使うため、ホスト側の Rust・Node.js や実際の API キーは不要です。検証用のアプリのポートは公開されません。

```sh
docker compose -p ackchat-verify -f docker-compose.yml -f docker-compose.verify.yml up -d --build --wait app
docker compose -p ackchat-verify -f docker-compose.yml -f docker-compose.verify.yml run --build --rm --no-deps rust-tests
docker compose -p ackchat-verify -f docker-compose.yml -f docker-compose.verify.yml run --build --rm --no-deps --use-aliases verify
docker compose -p ackchat-verify -f docker-compose.yml -f docker-compose.verify.yml up -d --force-recreate --wait db app
docker compose -p ackchat-verify -f docker-compose.yml -f docker-compose.verify.yml run --rm --no-deps --use-aliases verify node compose.mjs persistence
docker compose -p ackchat-verify -f docker-compose.yml -f docker-compose.verify.yml down --volumes
```

初回の結合テストでログイン、回答ストリーム、分岐、検索、接続先エラーを検証します。コンテナの作り直し後のテストで、変更済みの資格情報、履歴、接続鍵がボリュームに残ることを確認します。最後のコマンドは検証専用のコンテナとボリュームを削除します。

## 画面での確認

1. [セットアップ手順](../../README.md#サーバのセットアップ) に従って通常の構成を起動します。`.env` で作成したユーザでログインし、Responses API 対応接続と API エージェントを追加します。
2. 2件以上の発言を送り、途中経過・回答・所要時間を確認します。最初の発言を書き換えて送信し、バージョン選択と右ツリーの両方で元の回答を表示できることを確認します。
3. 発言に `ｶﾞ` と `ＡＢＣ１２３％` を含め、あいまい検索 `abc123% が` がその発言に一致し、元表記が強調されることを確認します。別々の発言にある語だけでは一致しないことと、完全一致で `%` と `_` がそのまま検索されることも確認します。
4. フォルダを作り、ドラッグでセッションをフォルダの内外へ移動します。エージェント名を変更し、過去の回答の「詳細」に従来の名前が残ることを確認します。
5. `docker compose restart app` 後にログイン状態、設定、履歴と各分岐が保持されることを確認します。
