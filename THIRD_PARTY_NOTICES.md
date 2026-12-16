# Third-party notices

## Rust dependencies

The Rust dependencies of the desktop app and headless server on x86-64 Linux, including their
license texts, are listed in [licenses/RUST-DEPENDENCIES.md](licenses/RUST-DEPENDENCIES.md).
The upstream notice for the native code bundled by `aws-lc-sys` 0.47.0 is in
[licenses/AWS-LC.txt](licenses/AWS-LC.txt).

The Rust license list includes the MIT licenses for `rusqlite` and `libsqlite3-sys`.
`libsqlite3-sys` bundles SQLite 3.53.2, whose source is dedicated to the public domain.
The SQLite source carries this blessing in place of a copyright notice.

> May you do good and not evil.
> May you find forgiveness for yourself and forgive others.
> May you share freely, never taking more than you give.

Regenerate the list from the repository root with `cargo-about` (built with its `cli` feature)
and check the dependency licenses with `cargo-deny`.

```bash
cargo about generate --locked --offline --fail -o licenses/RUST-DEPENDENCIES.md licenses/rust-notices.hbs
sed -i 's/[[:space:]]\+$//; ${/^$/d;}' licenses/RUST-DEPENDENCIES.md
cargo deny --locked check licenses
```

## Strata (MIT)

The page's chat components (sidebar, model menu, tool summary, artifact card, preview panel)
are adapted from Strata's web app: https://github.com/Niko1221/Strata

```
MIT License

Copyright (c) 2026 Niko1221 and the Strata contributors

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```

## Bytesized font (SIL OFL 1.1)

The pixel font bundled with the page (`web/src/assets/fonts/Bytesized.ttf`) is Bytesized, designed by Baltdev:
https://github.com/balt-dev/bytesized-gf

Copyright 2024 The Bytesized Project Authors (https://github.com/balt-dev/bytesized-gf).
This Font Software is licensed under the SIL Open Font License, Version 1.1, available with
a FAQ at https://openfontlicense.org. The full license text is in
[licenses/OFL-1.1-Bytesized.txt](licenses/OFL-1.1-Bytesized.txt).

## Figtree font (SIL OFL 1.1)

The page's text font is Figtree, bundled from the `@fontsource/figtree` package:
https://github.com/erikdkennedy/figtree

Copyright 2022 The Figtree Project Authors. Licensed under the SIL Open Font License,
Version 1.1; the full text is in [licenses/OFL-1.1-Figtree.txt](licenses/OFL-1.1-Figtree.txt).

## Emoji shortcodes and names (MIT; Unicode License v3)

The emoji the message box's picker offers (`web/src/lib/emoji-data.ts`, written by
`web/scripts/emoji-data.py`) are named by their shortcodes as GitHub's gemoji names them:
https://github.com/github/gemoji (MIT License, Copyright (c) GitHub, Inc.; the MIT License's
text is under Strata's above). Their names and order are Unicode's CLDR emoji data, under the
Unicode License v3, Copyright © 1991-2026 Unicode, Inc.; the full text is in
[licenses/Unicode-3.0.txt](licenses/Unicode-3.0.txt).
