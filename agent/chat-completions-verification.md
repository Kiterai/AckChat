# Chat Completions のツール呼び出し検証

[DeepSeek の Thinking Mode](https://api-docs.deepseek.com/guides/thinking_mode/#tool-calls) では、ツール実行後のリクエストに、ツールを呼んだ assistant メッセージの `reasoning_content` が必要。Chat Completions のストリームでは `delta.reasoning_content` が分割されるため、同じラウンド内で連結し、ツール呼び出しと一緒に返す。未送信のフィールドと空文字は区別する。

`cargo test --locked replays_reasoning_content_with_the_tool_call` で、ストリームから次のリクエストへの引き継ぎを確認できる。`tests/compose.mjs` の模擬 API は、Responses の 404 でフォールバックした後、ツール結果に対応する `reasoning_content` が正しくなければ HTTP 400 を返す。
