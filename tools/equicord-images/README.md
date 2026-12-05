# equicord-images

Fetches the newest Discord Phoenix image of each platform and runs the loader's
locator tests with all three set, in one command.

The images are read on any host, but the tests are not all built on every host.
Some loader modules and their tests only build on Windows, fewer build on Linux
and fewer again on macOS. A full run over all three images needs a Windows host.
On Linux or macOS the tool still sets all three variables, but only the tests
that build there read them.

It is a standalone crate (its own workspace), so its download and TLS deps stay
out of the loader builds. Nothing it downloads is ever run, the tests only read
the binaries.

## Setup

The update server's address is not in the repository. Ask a maintainer for it
and put it in `tools/equicord-images/manifest-url.local` (git ignores that
file) as one line: the manifest address template, with `{platform}`, `{arch}`
and `{channel}` where those values go. `EQUICORD_IMAGES_MANIFEST_URL` overrides
the file. Without either, the tool stops and says which file to create.

The loader build needs the bundled plugins, so run `pnpm install` and
`pnpm run bundle` in `plugins/` once first.

## Use

```
cd tools/equicord-images
cargo run --release
```

That fetches Windows x64, Linux x64 and macOS arm64, then runs
`cargo test -p equicord-loader -- --test-threads=1` in the repository root with
`EQUICORD_TEST_PE`, `EQUICORD_TEST_ELF` and `EQUICORD_TEST_MACHO` set to the
three binaries. Any `EQUICORD_TEST_*` already in your shell is cleared for that
run, so an image the tool could not fetch is reported as not fetched instead of
quietly testing whatever your shell pointed at. The last lines say which
version went into each variable and the pass, fail and ignore counts. A run
where no test passed or failed (a filter that matched nothing) counts as a
failure.

- `cargo run --release -- win-x64 osx-x64` picks the targets (one per platform).
- `cargo run --release -- -- gpui` passes a name filter to the test binary.
- `cargo run --release -- --repo ../../../other-checkout` runs the tests in
  another checkout with the same images.
- `cargo run --release -- --env` only fetches and prints the three variable
  assignments (PowerShell on Windows, sh elsewhere) to paste into your shell.
  Only those lines go to stdout, with an unset line for a target that was not
  fetched. Progress and the summary go to stderr.

## What it checks

Each package goes to `phoenix-images/<platform>-<arch>/` in the repository
root, which git ignores. The download is https only, capped at the size the
manifest gives and checked against its sha256. The package is a Brotli tar
holding `delta_manifest.json` and a `files` folder. Unpacking refuses links,
devices, absolute paths, `..`, names Windows cannot hold and anything outside
those two entries, stops at 3 GiB, and every file must match its hash in the
manifest with nothing missing or extra. It unpacks into a temporary folder and
renames it to the version only when all of that passed, then drops the package.
A later run finds the version folder and skips straight to the tests.

Old versions are not cleaned up. Delete `phoenix-images/` to get the space
back (about 2.5 GB for the three platforms).
