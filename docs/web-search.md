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

**Asking one engine.** `search` takes an `engine`: the model searches with that one alone when the
user asks for it ("look on Brave"), or when a search of them all found nothing useful. The tool
lists the engines the model may name, those for pages and those for pictures: SearXNG's that are
on in Settings → Web search, so one turned off there is never offered, and the model can say which
it has. An engine for pictures alone finds pictures, whether or not the call says `kind: "images"`.
One that isn't on is refused with the names of those that are, and one that doesn't answer (a
CAPTCHA, too many requests) says so rather than that nothing was found. The reply's step names the
engine. Without SearXNG there is no choice to make, and `engine` isn't offered.

**Only when asked for.** An engine that's on has a button for this in Settings → Web search, for
pages and for pictures: the other searches leave it out, and the model names it when the user asks
for it. It suits a site of one subject, whose results don't belong in every search. The tool
tells the model which engines these are. With every image engine marked so, a search for pictures
that names none is refused, saying which there are.

**More results.** `search` takes a `page`, from 1 to 10, for pages and pictures alike: the model
asks for the next one when the user wants more, or what it got wasn't enough. A web search gives
the model 6 results a page (Settings → Web search's "Results of a search", up to 10), an image
search as many as it asks for (below). SearXNG's own pages hold more than that, so what is left
of one is shown before the next is asked for, and nothing is skipped or shown twice. Engines
that have one page alone aren't asked for a second; when none has more, the model is told so.
DuckDuckGo, the fallback, has only what its first page held. The pages of a search are kept for
10 minutes after the last one asked for; past that, a later page is found by searching again
from the first, so it may differ a little. Each page counts as one of the answer's searches.

## Searching for pictures

With SearXNG answering, `search` also takes `kind: "images"`: the model asks for pictures when the
user wants to see something, or it needs a picture to use. The reply shows what was found as a
grid of thumbnails under its work; a click shows one larger, with links to the page it's on and
to the picture itself, which open in the browser. Without SearXNG, `search` doesn't offer it:
DuckDuckGo, the fallback, searches pages alone.

**The thumbnails come through Nektar.** The server fetches each one as the search runs, through
the same public-address check as a page (at most 1 MB each, 15 seconds for them all, 4 at a
time; JPEG, PNG or WebP), and keeps it in the store with the reply. The browser never asks
another site for them, so the grid shows the same later and offline, and the pictures go when
the chat goes. A result whose thumbnail can't be fetched is left out. An exported chat doesn't
carry them, as it doesn't carry a map's pictures. The picture itself, at its own size, is
fetched only when the user opens its link, or by `download_file` for the model's code.

**The model is told what was found, not shown it.** It gets a line for each picture: an id (the
first 8 characters of its thumbnail's hash), its title, its size when the engine says, the page
it's on and the picture's address. A model that sees pictures may look at the thumbnails it
chooses with `view_image` and an id, in this answer or a later one; each look counts against
"Pictures the model looks at", the same setting as for the sandbox's pictures. Later answers are
given the earlier searches' lines again.

**How many.** The model passes the number the user asks for as `count` ("two pictures" is 2), up
to "Image results" in Settings; a search that doesn't say finds as many as the setting. When a
thumbnail can't be fetched, a search with a `count` takes the next picture found in its place, so
two asked for are two shown when there are that many. The next page goes on after the last one
shown, as long as it asks for the same number.

**Which engines.** SearXNG has six image engines on by default (Bing, Brave, Google's
Programmable Search, DuckDuckGo, Pinterest and Wikimedia Commons) and about thirty more loaded
but off. Settings → Web search lists a chosen set under "Image engines": general image search
(Bing, Brave, Google's Programmable Search, Google Images, DuckDuckGo, Qwant, Yandex), free
to reuse (Wikimedia Commons, Openverse, Flickr, the Public Domain Image Archive) and social
(Pinterest). Icon sets, meme and GIF engines, regional search engines and small metasearch sites
aren't listed; one SearXNG has on all the same is, under "Other", so an engine a search asks is
never hidden. **DuckDuckGo's image engine is off in Nektar until turned on**, though SearXNG has
it on: DuckDuckGo blocks addresses that search too often. An image search always names the
engines it asks, and leaves out SearXNG's `categories=images`, which would add every image engine
SearXNG has on, those turned off in Nektar too. Engines SearXNG doesn't load at all (`inactive` in its settings, such as
DeviantArt or Wallhaven) need `inactive: false` in SearXNG's own `settings.yml` first.

The same card sets how many pictures a search returns at most ("Image results", 12 by default,
up to 50) and safe search for image searches: Off, Moderate (the default) or Strict, sent as
SearXNG's `safesearch`. Web searches keep SearXNG's own safe search.

It also sets how many rounds of one answer may search or open pages ("Rounds of searches and
pages", 10 by default, 1 to 100). A round is what the model asks for at once, so several pages
opened together take one. Each result tells the model how many are left. A call that couldn't be
read, cut off or not JSON, takes none.

An answer has more rounds than those, for its other tools: as many as each tool may be called, and
3 for loading skills. Settings → Model's "Fewest rounds of tool calls" (6 by default, 1 to 100) sets
how many it has at least, those of web search included, and "Rounds a message adds" (3 by default, up
to 50) how many more it has each time you steer it, any of which may search.

## Reading pages and files

The model's `open` tool reads what is at an address, whatever it is:

- **A web page** is cut down to its article's text, without navigation, menus and scripts. A
  link in it is written `[words](address)`, its address made whole against where the page is,
  after any redirect (and against the page's `<base>`, if it has an http or https one); links
  within the page, to the page itself, `javascript:` and `mailto:` ones are left out. After the
  text comes a list of the files the page links to: a link marked as a download
  (`<a download>`), or one whose name ends in an extension of up to 8 letters and digits that a web
  page's address doesn't have (anything but `.html`, `.htm`, `.php`, `.asp`, `.aspx`, `.jsp` and
  `.cgi`; and not all digits, so `/docs/3.12` is a page). The model gets 4,000 characters of a
  page (Settings → Web search's "Page the model reads", 500 to 100,000), a quarter of them kept
  for that list, so the cut doesn't drop it; a cut never splits an address.
- **Text of any other kind** (JSON, CSV, XML, code) is given as it is, its spaces, tabs and
  indents kept, up to 12,000 characters (Settings → Web search's "Text file the model reads",
  1,000 to 100,000): text by its type (`text/*`, or a charset Nektar knows; `charset=binary`
  isn't one) or by its first bytes (UTF-8, or UTF-16 by its byte-order mark), with no NUL byte
  in them unless it's UTF-16. No list of types decides it.
- **Anything else** isn't read, **a PDF** too: the model is told its type and size, and that
  `download_file` fetches it for code to read, when running code is on. The reply's step shows
  the same, not an error.
- **Nothing there** (404 or 410) is an error that says so and, while the answer has a round of
  searches left, points the model to `search`.

**Pages the model opens together are fetched side by side**: up to four at once, two of them from
one host. Each step shows its page as it comes; the model gets them, with their source numbers, in
the order it asked. A message that steers the reply waits for the pages under way, and one sent at
once, or Stop, keeps those that had come. Searches go one at a time, as search engines refuse
bursts of them.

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

## Maps

With web search on, the model also has `show_map`: asked where a place is, it names the places
(up to 10 on a map, 3 maps in an answer; Settings → Web search sets each, up to 50), and the
reply shows them on a map the user can move around in, with a card for each: its name, what it
is, where, a picture and a few lines from Wikipedia. The model is told what was found and where,
so its text agrees with the map. Maps that show data, a chart over a region, are for code to
draw.

**The server looks the places up.** It asks [Nominatim](https://nominatim.org), OpenStreetMap's
geocoder, once a place and at most once a second, as Nominatim's policy asks; when Nominatim
fails (not when it finds nothing) it asks [Photon](https://photon.komoot.io). A place neither
finds is named as not found, never guessed; with none found there's no map, and the step says
so. The card's lines and picture come from the Wikipedia article OpenStreetMap tags the place
with (Wikipedia's page summary), in the language of the user's question when the article has
one in it, else in the place's own. The picture is kept with the chat's files, so the card
still shows offline; the reply's step keeps the rest (the places, where they are, their cards),
and opening the chat again draws the same map without asking anything again. Later answers are
told what each map showed.

**The page draws the map** with [MapLibre GL](https://maplibre.org), loaded only when a reply
has a map. The tiles are [OpenFreeMap](https://openfreemap.org)'s vector tiles, fetched by the
page itself from `tiles.openfreemap.org` (no key, no account), in OpenFreeMap's `positron` style
coloured to the app's theme. In a reply, the map leaves the mouse wheel and one finger to the
chat's scrolling: Ctrl and the wheel, or two fingers, move it. Its full-size button gives it the
window. The attribution OpenStreetMap's licence asks for is on every map.

So a map tells these services what was asked: Nominatim, Photon and Wikipedia see the server's
address and the places' names, and OpenFreeMap sees the page's address and the part of the world
shown. No Google service is asked.

## Who Nektar says it is

Two identities, for two kinds of request:

- **Searches** go out as `Mozilla/5.0 (nektar local search)`, as they always have. Through
  SearXNG the string doesn't matter: SearXNG sends each engine headers of its own, and reads the
  caller's User-Agent only in its limiter, which Nektar's settings turn off. It reaches only
  DuckDuckGo, when Nektar asks it directly, and that is left alone: search engines get nothing
  from Nektar but its users' searches.
- **Pages the model opens, files it downloads and the places it looks up** go out as
  `Nektar/<version>`, with nothing about the user. Data services ask for an honest name
  (Nominatim's and Wikimedia's policies), and some refuse anything that claims to be a browser:
  Overpass answers that with 406, and OpenStreetMap's tile server with a picture saying "Access
  blocked".

Both fetch the same way: public addresses only, redirects checked, no cookies or credentials (see
[Files from the web](sandbox.md#files-from-the-web)).
