# From a phone, over Tailscale

`nektar-server` can run on a desktop with a GPU and serve its page to your own devices
elsewhere, a phone included, over [Tailscale](https://tailscale.com). A reverse proxy on that
machine, Caddy, gives it a name of its own with a certificate, `https://nektar.example.dev`, and
listens only on the machine's tailnet address, so only devices on your tailnet reach it. Nektar
itself has no login: the tailnet is what keeps others out.

Nektar answers only to this machine's own names (`127.0.0.1`, `localhost`) unless told another:
`--allow-host nektar.example.dev`. A request under that name is one the proxy forwards, from
this machine; under any other name it is refused, as before.

On a phone, the page installs as an app: in Chrome on Android, the menu's **Add to Home
screen**, then **Install**. It opens in a window of its own, with the hummingbird as its icon.
At a phone's width, the conversation list covers the page while it's open, and Enter makes a
new line: the arrow button sends. A chat or project shows its ⋯ there all the time, and a long
press opens the same menu; there's no dragging, so a chat or a project moves into another
project from that menu's Move to project. The chats are the server's: those on the desktop machine, not
the laptop's.

`deploy/` has what the desktop machine needs, for `nektar.ciddan.dev` and ComfyUI at
`comfy.ciddan.dev`, with the domain's DNS at DigitalOcean. Change the names for yours.

1. **Nektar.** Build the server with the page, and run it as a user service that starts
   llama.cpp with it. Stop a `nektar-server` started by hand first: the service takes port 8790.

   ```bash
   pnpm --dir web install && pnpm --dir web build
   cargo build --release -p nektar-server
   cp deploy/nektar-server.service ~/.config/systemd/user/
   systemctl --user enable --now nektar-server
   loginctl enable-linger
   ```

   The service runs `~/Development/nektar/target/release/nektar-server`; change the path if the
   checkout is elsewhere. It searches the web through SearXNG at `127.0.0.1:8888` (see
   [Web search through SearXNG](web-search.md)), and through DuckDuckGo while that
   doesn't answer. `journalctl --user -u nektar-server` shows its output.

2. **DNS.** At DigitalOcean, add an A record for each name, `nektar` and `comfy`, with the
   machine's tailnet address, `tailscale ip -4`. Anyone can look the address up, but only the
   tailnet can reach it. Make an API token with write access to the domain's records, for
   Caddy's certificates.

3. **Caddy.** Let's Encrypt can't reach a tailnet address, so Caddy proves the names through
   DNS records instead, which takes a Caddy built with the DigitalOcean module. Install the
   distribution's package for its service and user, then build the one with the module beside
   it:

   ```bash
   sudo pacman -S caddy go
   go run github.com/caddyserver/xcaddy/cmd/xcaddy@latest build --with github.com/caddy-dns/digitalocean
   sudo install caddy /usr/local/bin/caddy
   ```

   Then put the configuration in place: the Caddyfile, the token and the tailnet address in
   `caddy.env` (from `caddy.env.example`), and the service's drop-in, which runs that Caddy
   after Tailscale.

   ```bash
   sudo cp deploy/Caddyfile /etc/caddy/Caddyfile
   sudo install -m 600 deploy/caddy.env.example /etc/caddy/caddy.env
   sudoedit /etc/caddy/caddy.env
   sudo mkdir -p /etc/systemd/system/caddy.service.d
   sudo cp deploy/caddy.service.d/tailnet.conf /etc/systemd/system/caddy.service.d/
   sudo sh -c 'set -a; . /etc/caddy/caddy.env; /usr/local/bin/caddy validate --config /etc/caddy/Caddyfile'
   sudo systemctl daemon-reload
   sudo systemctl enable --now caddy
   ```

   The first start gets the certificates, which takes a minute: `journalctl -u caddy` shows it.

4. **The phone.** With Tailscale on, open `https://nektar.ciddan.dev`, and install it.

ComfyUI's name works while ComfyUI runs on port 9200; otherwise it answers 502. ComfyUI has no
login either, and Caddy changes nothing about where ComfyUI itself listens: one started with
`--listen` is still open on the LAN.

The laptop's desktop app can use this server too, in place of its own: see
[The desktop app on another machine's server](remote-server.md).
