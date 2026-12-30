# The desktop app on another machine's server

Nektar's desktop app can open its window on a `nektar-server` on another machine instead of
starting its own: a laptop then uses the chats, models, skills and ComfyUI of the machine with
the GPU, over the tailnet. In the app's **Settings**, under **General**, turn **Remote server**
on, write the server's address, `https://nektar.ciddan.dev`, and press **Connect**. The app
checks that the server answers, then starts again on it. Turn it off and press **Use this
computer** to go back; the address is kept for next time. Only the desktop app has the setting,
not a browser.

The app keeps the choice in `~/.config/io.github.ciddan.nektar/app.json`:

```json
{ "remote": true, "server": "https://nektar.ciddan.dev" }
```

`NEKTAR_SERVER=https://nektar.ciddan.dev` names a server for one launch, in place of the
setting, and an empty `NEKTAR_SERVER=` uses the laptop's own server, whatever the setting says.

In remote mode the app starts no server, flm or llama.cpp of its own. It asks the server at
`/server` before it opens the window, which is titled with the server's machine and shows the
blue bird.
Files dropped on the window or pasted from the file manager still reach the page, which sends
them to the server. If the server doesn't answer (Tailscale off, the machine asleep, or the name
not allowed with `--allow-host`), the app says why and offers **Try again**, **Use this
computer**, which starts the laptop's own server and models for this launch, or **Quit**.

The server has to answer to the name the app uses: run it behind a reverse proxy, started with
`--allow-host` naming it. [From a phone, over Tailscale](phone.md) sets that up, with Caddy, on
the machine with the GPU.

## On Windows

The server needs Linux, so on Windows the app always opens on another machine's, and refuses
**Use this computer** in Settings. Name the server before the first start, in
`%APPDATA%\io.github.ciddan.nektar\app.json`, as above, or with `NEKTAR_SERVER`; without one the
app says so and quits. After that, Settings can change the address.

## The blue hummingbird

A page the server sends under an `--allow-host` name, so through the proxy to another machine,
is marked as served elsewhere: the hummingbird is blue with a purple crest instead of orange,
the tab's title names the server's machine (`Nektar — tower`), and the icons are the blue
bird's, so an installed phone app shows it too (after the phone fetches the icons again).
Under `localhost` or `127.0.0.1` the page is this machine's own, with the orange bird. The
page asks nothing for this: the server marks it as it sends it. `GET /server` says the same as
JSON, `{"place": "remote", "hostname": "tower"}`, for the desktop app.
