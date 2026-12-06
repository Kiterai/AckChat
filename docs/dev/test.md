# テスト手順

## Docker Compose での自動検証

以下の Compose コマンドはリポジトリルートで実行し、`-f` の先頭には `docker-compose.yml` を指定します。検証には新規の `ackchat-verify` プロジェクトを使います。検証用の PostgreSQL と模擬 Responses API をコンテナ内で使うため、ホスト側の Rust・Node.js や実際の API キーは不要です。検証用のアプリのポートは公開されません。

```sh
docker compose -p ackchat-verify -f docker-compose.yml -f tests/compose/docker-compose.verify.yml up -d --build --wait app
docker compose -p ackchat-verify -f docker-compose.yml -f tests/compose/docker-compose.verify.yml run --build --rm --no-deps rust-tests
docker compose -p ackchat-verify -f docker-compose.yml -f tests/compose/docker-compose.verify.yml run --build --rm --no-deps --use-aliases verify
docker compose -p ackchat-verify -f docker-compose.yml -f tests/compose/docker-compose.verify.yml up -d --force-recreate --wait db app
docker compose -p ackchat-verify -f docker-compose.yml -f tests/compose/docker-compose.verify.yml run --rm --no-deps --use-aliases verify node compose.mjs persistence
docker compose -p ackchat-verify -f docker-compose.yml -f tests/compose/docker-compose.verify.yml down --volumes
```

初回の結合テストでログイン、回答ストリーム、分岐、検索、接続先エラーを検証します。コンテナの作り直し後のテストで、変更済みの資格情報、履歴、接続鍵がボリュームに残ることを確認します。最後のコマンドは検証専用のコンテナとボリュームを削除します。

## 実モデルでのベクトル検索測定

次のコマンドは、新規の検証プロジェクトで実行します。`migration` は旧スキーマに保存した履歴の移行をトランザクションで確認します。`index` は合成データ1000ターン（2000メッセージ）を投入して処理完了まで計測し、`search` は日本語の言い換え10件の順位と、単発の埋め込み生成・連続検索API・DB内の検索SQLの時間を出力します。

```sh
docker compose -p ackchat-vector-verify -f docker-compose.yml -f tests/compose/docker-compose.verify.yml -f tests/compose/docker-compose.benchmark.yml --profile real-embeddings up -d --build --wait app embeddings
docker compose -p ackchat-vector-verify -f docker-compose.yml -f tests/compose/docker-compose.verify.yml -f tests/compose/docker-compose.benchmark.yml --profile real-embeddings run --build --rm --no-deps benchmark migration
docker compose -p ackchat-vector-verify -f docker-compose.yml -f tests/compose/docker-compose.verify.yml -f tests/compose/docker-compose.benchmark.yml --profile real-embeddings run --rm --no-deps benchmark index 1000
docker compose -p ackchat-vector-verify -f docker-compose.yml -f tests/compose/docker-compose.verify.yml -f tests/compose/docker-compose.benchmark.yml --profile real-embeddings run --rm --no-deps benchmark search
docker compose -p ackchat-vector-verify -f docker-compose.yml -f tests/compose/docker-compose.verify.yml -f tests/compose/docker-compose.benchmark.yml --profile real-embeddings down --volumes
```

処理中に別端末から同じプロジェクト・Composeファイル指定で `stats --no-stream` を実行すると、各サービスのCPU使用率（1論理コアが100%）とコンテナメモリを確認できます。RTX 30シリーズでCUDAと比較する場合は、すべてのコマンドに `-f tests/compose/docker-compose.benchmark-gpu.yml` を追加し、別のプロジェクト名を使います。VRAMとGPU使用率は処理中に `nvidia-smi` で測定します。

測定例（Core i7-12700K、RTX 3060 Ti 8 GiB、TEI 1.9.4、PostgreSQL 17.12、pgvector 0.8.3、埋め込みサービスに2論理コアを割り当て）：

| 項目 | CPU | GPU（CUDA FP16推論） |
| --- | ---: | ---: |
| 事前処理：2000メッセージ | 21.86秒（91.49件/秒） | 12.49秒（160.10件/秒） |
| クエリ埋め込み：p50 / p95 | 7.53 / 9.77 ms | 9.94 / 12.32 ms |
| 検索API：p50 / p95 | 9.83 / 11.62 ms | 8.88 / 10.78 ms |
| 検索API：30秒間の逐次リクエスト | 100.42件/秒 | 109.31件/秒 |
| PostgreSQLの検索SQL：平均 | 1.05 ms | 1.00 ms |
| 言い換えの上位1件 / 5件に入った正解 | 10/10 / 10/10 | 10/10 / 10/10 |

以下は処理中に採取したコンテナ統計です。CPU使用率・メモリの平均やピークではありません。

| 工程・サービス | CPU構成：CPU / メモリ | GPU構成：CPU / メモリ |
| --- | ---: | ---: |
| 事前処理・埋め込み | 178.4% / 893 MiB | 78.4% / 1007 MiB |
| 事前処理・DB | 10.0% / 35 MiB | 10.6% / 52 MiB |
| 事前処理・アプリ | 7.2% / 4.9 MiB | 6.2% / 5.1 MiB |
| 連続検索・埋め込み | 168〜169% / 893 MiB | 71〜74% / 1009 MiB |
| 連続検索・DB | 19〜20% / 38 MiB | 約21% / 56 MiB |
| 連続検索・アプリ | 6.0〜6.2% / 4.9〜5.8 MiB | 6.2〜6.3% / 約25 MiB |

GPU構成でのボード全体のGPU使用率は、安定したサンプルで事前処理時におおむね25〜42%、連続検索時におおむね34〜41%。VRAM使用量はどちらも約2.4 GiBで、起動前の約2.0 GiBからの増分は約0.4 GiBです。画面描画など他の用途を含みます。CPU構成のコンテナはGPUを使用しません。

GPUで事前処理のスループットは約1.75倍になりました。短いクエリを1件ずつ処理する検索では差が小さく、埋め込みサービス単体の測定ではCPUの方が速い結果でした。

この例はウォーム起動後の短いメッセージが中心の合成データで、2000メッセージが2000チャンクになります。キューと埋め込みのテーブル・索引の合計は約3.71 MiBでした。実履歴での精度や大量データでの性能を示す測定ではありません。言い換え10件について、完全一致・あいまい検索とも正解は0件でした。

## 画面での確認

1. [セットアップ手順](../../README.md#サーバのセットアップ) に従って通常の構成を起動します。`.env` で作成したユーザでログインし、Responses API 対応接続と API エージェントを追加します。
2. 2件以上の発言を送り、途中経過・回答・所要時間を確認します。最初の発言を書き換えて送信し、バージョン選択と右ツリーの両方で元の回答を表示できることを確認します。
3. 発言に `ｶﾞ` と `ＡＢＣ１２３％` を含め、あいまい検索 `abc123% が` がその発言に一致し、元表記が強調されることを確認します。別々の発言にある語だけでは一致しないことと、完全一致で `%` と `_` がそのまま検索されることも確認します。
4. フォルダを作り、ドラッグでセッションをフォルダの内外へ移動します。エージェント名を変更し、過去の回答の「詳細」に従来の名前が残ることを確認します。
5. `docker compose restart app` 後にログイン状態、設定、履歴と各分岐が保持されることを確認します。
