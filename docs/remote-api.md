# A remote API

Nektar can also chat with the models of an OpenAI-compatible API elsewhere, such as OpenAI,
OpenRouter, or a vLLM, Ollama or LM Studio server on another machine. Set it up in Settings
under Remote API: its address as its documentation gives it (`https://api.openai.com/v1`,
`https://openrouter.ai/api/v1`, `http://gpu-box:8000/v1`) and its key. Its models are listed
beside the ones here, under its own heading, and a chat with one of them goes there. With
`flm serve` and `llama-server` both stopped, they are the only ones, so the server works
without either.

The settings are kept in `[remote_api]` in the config file, and the key in `remote-api-key`
beside it, which only its owner can read. The page never sees the key; the server adds it to
the requests it sends there, which carry nothing else of the page's, neither its cookie nor
Nektar's own key. `--remote-url` (or `NEKTAR_REMOTE_URL`) and `NEKTAR_REMOTE_KEY` take the
place of the saved address and key, for the server run on its own.

```toml
[remote_api]
url = "https://openrouter.ai/api/v1"
name = "OpenRouter"                # its models' heading; absent: its host
models = ["openai/gpt-4.1"]        # the ones to offer; absent: all it lists that can chat
context = 131072                   # the context of a model its list doesn't give one for
pictures = true                    # whether such a model reads pictures
```

A model list that says nothing of a model's context (OpenAI's) leaves the context meter and
the summarizing of long conversations to `context`, 32,768 when it isn't set; lists that do
(OpenRouter's `context_length`, vLLM's `max_model_len`, llama-server's `meta.n_ctx`) are used
as they are, and so is the list of what a model reads that OpenRouter and llama-server give. The list is asked for at most every 30 seconds.

A request there goes with OpenAI's field names: no `enable_thinking`, which isn't one of them,
and none of its models' earlier reasoning, which some refuse. A chat's reasoning level goes as
`reasoning_effort` (Off as `none`, Default as nothing at all): the list doesn't say which levels
a model has, so each is offered Off, Low, Medium and High. A level a model refuses with
"Unsupported value" is asked again without a level, and from then on that level is no longer
offered for it; a model that refuses the field itself, or every level, is offered none. A model that refuses a field it can do without, such as `temperature` for
OpenAI's reasoning models, or `top_k` for OpenAI's others, is asked again without it, and from
then on its requests go without it. So a model's sampling settings (Settings → Model) go to the
APIs that take them, OpenRouter, vLLM or LM Studio, and drop away where they don't. A llama-server sends its timings with each reply, and the Monitor shows them as
for llama.cpp here: its own reading and writing, with the network's time under Other. Another
API's usage has no timings, so the Monitor times its turns as they stream: reading the prompt
until the first token (text, reasoning or a tool call), writing after it, both over the network.
