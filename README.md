# UGC Movie Poster Watcher

Watches a configured loyalty catalogue page for new movie posters and sends a notification through [ntfy](https://ntfy.sh/).

It is a single static Rust binary shipped in an empty `scratch` image: no shell, no package manager, no Python, no runtime libraries, and no external CA bundle.

All instance-specific values (catalogue URL, ntfy server, topic and token) are required at runtime and are never stored in this repository.

## How it works

- Checks `TARGET_URL` immediately at startup, then every `CHECK_INTERVAL_SECONDS` (default: one hour).
- Reads the « Cadeaux culture » section and keeps entries whose title mentions *affiche* (movie posters), ignoring VOD and other rewards.
- Identifies each poster by its image URL, falling back to its normalized title.
- Notifies for every new poster listing, including sold-out posters, and shows the current status in the message.
- The first run records the posters already listed without notifying, unless `NOTIFY_ON_FIRST_RUN=true`.
- Failed fetches or notifications are retried on the next check. A page with no recognizable posters is treated as an error, not as an empty catalogue.
- Seen posters are stored in a JSON file on a Docker volume. Removed posters stay remembered and are not announced again if they return.

## Quick start

Requirements: Docker with Compose, and an ntfy topic.

```sh
cp .env.example .env
# Fill in TARGET_URL, NTFY_URL and NTFY_TOPIC in .env.
docker compose up -d --build
docker compose logs -f
```

To use the image published by GitHub Actions instead of building locally:

```sh
docker compose pull
docker compose up -d --no-build
```

To test notifications immediately on a fresh installation, set `NOTIFY_ON_FIRST_RUN=true`, remove the state volume with `docker compose down -v`, and start again. Set it back to `false` afterwards.

The container runs as UID/GID `65532` with a read-only root filesystem. State lives on the `state` named volume mounted at `/data`. If you replace it with a bind mount, make sure UID `65532` can write to it.

## Configuration

All settings live in `.env`; see [`.env.example`](.env.example).

| Variable | Default | Description |
|---|---|---|
| `TARGET_URL` | **required** | Catalogue page to watch |
| `CHECK_INTERVAL_SECONDS` | `3600` | Seconds between checks |
| `REQUEST_TIMEOUT_SECONDS` | `30` | HTTP timeout for catalogue and ntfy requests |
| `NTFY_URL` | **required** | ntfy server base URL |
| `NTFY_TOPIC` | **required** | ntfy topic; 1–64 letters, digits, `-` or `_` |
| `NTFY_TOKEN` | empty | Optional access token sent as `Authorization: Bearer …` |
| `NTFY_PRIORITY` | `3` | ntfy priority from `1` to `5` |
| `NOTIFY_ON_FIRST_RUN` | `false` | Notify for existing posters when no state file exists |
| `STATE_FILE` | `/data/state.json` | State file path inside the container |
| `IMAGE_NAME` | `ghcr.io/loan-mgt/ugc-movie-poster` | Compose image name |
| `IMAGE_TAG` | `latest` | Compose image tag |

Because an unauthenticated ntfy topic can be subscribed to by anyone who knows its name, use a long random topic. If your ntfy server requires authentication, create an access token and set `NTFY_TOKEN`.

Subscribe with your own server and topic:

```sh
ntfy subscribe "$NTFY_URL/$NTFY_TOPIC"
```

The notification opens the product page when the poster is orderable, otherwise the catalogue page. It includes the poster image URL in the message body.

## Resetting state

```sh
docker compose down -v
```

The next start is treated as a first run again.

## Container image and CI

[`.github/workflows/docker-publish.yml`](.github/workflows/docker-publish.yml) builds and publishes multi-architecture images (`linux/amd64`, `linux/arm64`) to:

```text
ghcr.io/loan-mgt/ugc-movie-poster
```

- Pushes to `main` or `master` publish `latest` and a branch tag.
- Tags such as `v1.2.3` publish `1.2.3`, `1.2` and the full version tag.
- Pull requests build the image without pushing it.

Publish a tag with:

```sh
git tag v0.1.0
git push origin v0.1.0
```

If the package is private, log in before pulling:

```sh
echo "$GITHUB_TOKEN" | docker login ghcr.io -u <github-user> --password-stdin
```

The final image contains only the compiled musl binary and an empty `/data` directory; the `linux/amd64` image is about 2.2 MB. TLS roots are embedded through `webpki-roots`, and Docker provides `/etc/resolv.conf` and `/etc/hosts` for DNS.

## Development

Requires Rust with Cargo.

```sh
cargo test
cargo build --release
```

Pinned versions:

- Builder image: `rust:1.100.1-alpine3.25`
- `ureq 3.6.0` with `rustls 0.23.49` (Ring crypto provider) and `webpki-roots`
- `url 2.5.9`, `serde_json 1.0.157`, `html-escape 0.3.1`

Release builds use `opt-level = "z"`, full LTO, one codegen unit, abort-on-panic and symbol stripping. Dependencies are locked in `Cargo.lock`.
