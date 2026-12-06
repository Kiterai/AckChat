# Chat Completions のツール呼び出し検証

[DeepSeek の Thinking Mode](https://api-docs.deepseek.com/guides/thinking_mode/#tool-calls) では、ツール実行後のリクエストに、ツールを呼んだ assistant メッセージの `reasoning_content` が必要。Chat Completions のストリームでは `delta.reasoning_content` が分割されるため、同じラウンド内で連結し、ツール呼び出しと一緒に返す。未送信のフィールドと空文字は区別する。

Gemini の OpenAI 互換ストリームには、`index` なしで `id` のある `tool_calls` が届く。`index` がない場合は `id` で呼び出しを識別し、[思考署名](https://ai.google.dev/gemini-api/docs/openai)（`tool_calls[].extra_content.google.thought_signature`）などの追加情報も、元の呼び出しに付けて返す。

`cargo test --locked chat::completions` で、ストリームから次のリクエストへの引き継ぎを確認できる。`tests/compose.mjs` の模擬 API は、Responses の 404 でフォールバックした後、`index` なしの呼び出しを送り、ツール実行後のリクエストに `reasoning_content` と思考署名がなければ HTTP 400 を返す。
