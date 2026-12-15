# Web search

With web search on, the model can search and read pages before it answers.

**Run SearXNG for web search.** Without a search engine of its own, the chat asks DuckDuckGo's
plain results page directly, and that is a last resort. DuckDuckGo answers searches that come
from a program, a few in a row, with a bot check instead of results; then web search is off for
five minutes, and the reply says so. Searches that keep coming can get the machine's address
blocked for hours. [SearXNG](https://docs.searxng.org)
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

## Reading pages and files

The model's `open` tool reads what is at an address, whatever it is:

- **A web page** is cut down to its article's text, without navigation, menus and scripts. A link
  in it is written `[words](address)`, its address made whole against where the page is, after
  any redirect (and against the page's `<base>`, if it has an http or https one); links within
  the page, to the page itself, `javascript:` and `mailto:` ones are left out. After the text
  comes a list of the files the page links to: a link marked as a download (`<a download>`), or
  one whose name ends in an extension of up to 8 letters and digits that a web page's address
  doesn't have (anything but `.html`, `.htm`, `.php`, `.asp`, `.aspx`, `.jsp` and `.cgi`; and
  not all digits, so `/docs/3.12` is a page). The model gets 4,000 characters of a page, a
  quarter of them kept for that list, so the cut doesn't drop it; a cut never splits an address.
- **Text of any other kind** (JSON, CSV, XML, code) is given as it is, its spaces, tabs and
  indents kept, up to 12,000 characters: text by its type (`text/*`, or a charset Nektar knows;
  `charset=binary` isn't one) or by its first bytes (UTF-8, or UTF-16 by its byte-order mark),
  with no NUL byte in them unless it's UTF-16. No list of types decides it.
- **Anything else** isn't read, **a PDF** too: the model is told its type and size, and that
  `download_file` fetches it for code to read, when running code is on. The reply's step shows
  the same, not an error.
- **Nothing there** (404 or 410) is an error that says so and, while the answer has a round of
  searches left, points the model to `search`.

Pages and text files are read for at most 10 seconds and 3 MB. A page whose elements nest more
than 512 deep isn't read: the parser's time grows with the square of the depth, and no real
page nests nearly as deep. A cut text says how long it was; for a text file, `download_file`
gives code all of it. The step keeps a page's links (30 at most, files first, none with an
address longer than 300 characters, their words cut to 80), and later answers are given them
again, with the searches' results by title and address, so an address found in one answer can
be fetched in the next.

**PDFs are read in the sandbox, not by the server.** A PDF is a program of sorts for its reader,
and one made to harm it is small: in testing, a 632-byte PDF drew itself until the reader's
stack overflowed and the whole server stopped (a stack overflow can't be caught on a thread),
and a 1.5 kB one made the reader take 256 MB of memory. So `open` says what a PDF is, and code
reads it from `/work/in` after `download_file`, in a container whose time and memory are
bounded.

## Who Nektar says it is

Two identities, for two kinds of request:

- **Searches** go out as `Mozilla/5.0 (nektar local search)`, as they always have. Through
  SearXNG the string doesn't matter: SearXNG sends each engine headers of its own, and reads the
  caller's User-Agent only in its limiter, which Nektar's settings turn off. It reaches only
  DuckDuckGo, when Nektar asks it directly, and that is left alone: search engines get nothing
  from Nektar but its users' searches.
- **Pages the model opens and files it downloads** go out as `Nektar/<version>`, with nothing
  about the user. Data services ask for an honest name (Nominatim's and Wikimedia's policies), and
  some refuse anything that claims to be a browser: Overpass answers that with 406, and
  OpenStreetMap's tile server with a picture saying "Access blocked".

Both fetch the same way: public addresses only, redirects checked, no cookies or credentials (see
[Files from the web](sandbox.md#files-from-the-web)).
