# http-client

HTTP, HTTPS and WebSockets to services, for other workers. `http` and `web` answer requests, and this one sends them.

- `request`: one whole answer, or its first `most_bytes`. A text or a multipart `form` goes along
- `fetch`: the same with bytes, for files and for what may be no text, past the proxy when it has to be
- `events`: the events of an answer (SSE) as they arrive, as a stream, or with `raw` its bytes
- `socket`: a WebSocket, as the stream of what comes. `tell` sends on it, a text or bytes
- `cancel`: ends a request or a socket by its `id`

`local_only` refuses what is not on this machine. Connections are kept for the next request. `HTTP_CLIENT_REACHES` can name the
machines it may reach, for example `api.openai.com:443,api.deepseek.com:443`. Without it every one is allowed.

It speaks HTTP/1.1 and does not follow redirects.

    iiic test .
