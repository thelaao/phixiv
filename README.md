# phixiv

[pixiv](https://www.pixiv.net/) embed fixer written in Rust. If you run into any issues or have any suggestions to make this service better, please feel free to [open an issue](https://github.com/thelaao/phixiv/issues/new).

Replace `pixiv` with `phixiv` or `ppxiv` in a Pixiv link to get working previews in apps like Discord and Telegram.

## How to use

Change the domain in the link:

```text
https://www.pixiv.net/en/artworks/124748386
-> https://www.phixiv.net/en/artworks/124748386
```

You can also use `ppxiv.net`:

```text
https://www.ppxiv.net/en/artworks/124748386
```

### Compact previews

Use a `c.` host to omit the artwork description from the preview:

```text
https://c.phixiv.net/en/artworks/124748386
https://c.ppxiv.net/en/artworks/124748386
```

### Languages and translation

You can keep the Pixiv language prefix in the link:

```text
https://www.phixiv.net/en/artworks/124748386
https://www.phixiv.net/zh_tw/artworks/124748386
https://www.phixiv.net/ko/artworks/124748386
```

Add `?tl` to use Pixiv's auto-translated title and description:

```text
https://www.phixiv.net/en/artworks/124748386?tl
```

## Selecting images

Image indices start at **1**. Add an index after the artwork ID.

| Goal | Example |
|---|---|
| First image | `https://www.phixiv.net/artworks/124748386` |
| Second image | `https://www.phixiv.net/artworks/124748386/2` |
| First through fourth images | `https://www.phixiv.net/artworks/124748386/1-4` |
| Pick specific images | `https://www.phixiv.net/artworks/124748386/1,3,5` |
| Pick a later group | `https://www.phixiv.net/artworks/124748386/11-20` |

Notes:

- Ranges are inclusive: `1-4` selects images 1, 2, 3, and 4.
- Comma lists select specific images. You can mix ranges too, such as `1,3-5`.
- Empty list entries are ignored, so `1,3,` and `1,,3` both work like `1,3`.
- Selecting up to 4 images uses the standard preview. Selecting more than 4 images or using a comma list uses the Discord component preview.
- The Discord component preview shows up to 10 images in its gallery. Use ranges like `1-10` and `11-20` to choose different groups.
- If an index is larger than the number of images, it is clamped to the available images.
- The `page` query parameter can override the index in the path.

### Supported artwork links

```text
/artworks/:id
/:language/artworks/:id
/artworks/:id/:index
/:language/artworks/:id/:index
```

Ugoira artworks are supported and can use an MP4 preview when enabled by the host.

## Discord previews

phixiv supports two preview styles:

- **Standard preview** — uses Open Graph and Twitter metadata for the selected image.
- **Discord component preview** — used for larger selections and comma-separated lists. It includes clickable title and author links, the description, and a media gallery of up to 10 images.

## Technical details

### Endpoints and functions

| Endpoint | Purpose |
|---|---|
| `GET /health` | Health check, returns `{"health":"UP"}` |
| `GET /e` | oEmbed-like endpoint using `n` (author name) and optional `i` (author ID) |
| `GET /i/:path_first/*path_rest` | Proxies Pixiv images through `PXIMG_BASE` |
| `GET /api/v1/statuses/:id` | Returns Mastodon/ActivityPub-style status JSON with selected media attachments |
| `GET /api/info` | Deprecated; returns a message pointing users to the Pixiv API |

Unmatched routes redirect to Pixiv with HTTP `307`. The root path `/` redirects to `HOME_REDIRECT` when set, otherwise `PROVIDER_URL`.

### Caching

Raw Pixiv AJAX responses are cached in memory using the `cached` crate with an LRU cache keyed by `(clean_illust_id, language)`. Only upstream `200` and `404` responses are cached. Processed listings, rendered HTML, Activity JSON, and proxied images are not cached.

### Environment variables

| Variable | Default | Purpose |
|---|---|---|
| `PORT` | `3000` | Listen port |
| `PXIMG_BASE` | `https://i.pximg.net/` | Upstream base URL for the image proxy |
| `PROVIDER_NAME` | `phixiv` | Provider name shown in embeds |
| `PROVIDER_URL` | `https://github.com/thelaao/phixiv` | Default redirect target for `/` |
| `HOME_REDIRECT` | unset | Optional redirect target for `/` (overrides `PROVIDER_URL`) |
| `USER_AGENT` | Chrome desktop UA | User-Agent for Pixiv AJAX requests |
| `UGOIRA_ENABLED` | `false` | Set to `true` to expose ugoira MP4 URLs |
| `BOT_FILTERING` | `false` | Set to `true` to redirect non-bot User-Agents on artwork routes to Pixiv |
| `THUMBNAIL_TYPE` | unset | Replaces `img-master` in proxied image paths when set |
| `PIXIV_COOKIE` | unset | Comma-separated `PHPSESSID` value(s); one is selected per Pixiv request |
| `RUST_LOG` | `info` | Logging filter |

### Running locally

```powershell
cargo build
cargo test
cargo run
```

Docker:

```powershell
docker build -t phixiv .
docker run --rm -p 3000:3000 phixiv
```

## Ugoira support

Ugoira (animated) artworks require the companion project [phixiv-proxy](https://github.com/thelaao/phixiv-proxy) to convert them to MP4.

An example [`docker-compose.yml`](./docker-compose.yml) is included showing phixiv together with phixiv-proxy. Uncomment `PIXIV_COOKIE=your_cookie` in each service that requires it and replace it with your Pixiv cookie.
