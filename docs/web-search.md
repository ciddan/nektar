# Web search

With web search on, the model can search and read pages before it answers. Without a search
engine of its own, the chat searches DuckDuckGo's plain results page, which answers a few
searches in a row with a bot check instead of results; then web search is off for five minutes,
and the reply says so. [SearXNG](https://docs.searxng.org)
asks several engines at once (Google, Bing, Brave, DuckDuckGo, Wikipedia and more), so one
that refuses doesn't stop the search. It runs beside Nektar, not in it: a Python service of its
own, here in a Podman container. `deploy/searxng/` has its settings and the container's user
service, which listens on `127.0.0.1:8888` only:

```bash
sudo pacman -S podman
mkdir -p ~/.config/searxng ~/.config/containers/systemd
cp deploy/searxng/settings.yml ~/.config/searxng/
sed -i "s/ultrasecretkey/$(openssl rand -hex 32)/" ~/.config/searxng/settings.yml
cp deploy/searxng/searxng.container ~/.config/containers/systemd/
systemctl --user daemon-reload
systemctl --user start searxng
systemctl --user enable --now podman-auto-update.timer
```

The first start downloads SearXNG's image. Starting it at boot comes with the container file,
and `loginctl enable-linger` starts it without a login. `curl -s
'http://127.0.0.1:8888/search?q=test&format=json' | head -c 300` shows results when it works. The
settings turn on the JSON results Nektar reads and turn off the limiter, which is for public
instances. SearXNG refuses to start while the secret is still `ultrasecretkey`.
`podman-auto-update.timer` keeps the image current: SearXNG reads other sites' result pages,
and its updates follow their changes.

Then start Nektar with `--searx http://127.0.0.1:8888` (or `NEKTAR_SEARX`), as
`deploy/nektar-server.service` does. Nektar checks that SearXNG answers before each search, and
uses DuckDuckGo while it doesn't.

Settings → Web search lists SearXNG's engines and DuckDuckGo, each with a switch, and shows what
each answered in the last search: an engine that keeps answering with a CAPTCHA is one to turn
off for a while. The same search again within 10 minutes, as when a reply is written again, gets
the results found the first time, so the engines see each query once.
