# Khetm

> **Status: early / experimental — foundation stage.**
> Khetm is a new, independent open-source project. The social-network
> features described below are the project's direction, **not** features
> that exist today. What exists today is the inherited foundation
> described under [Current state](#current-state).

## Vision

Khetm aims to become a social network for sharing media and files and
collaborating on them — a place where people publish, discover, discuss,
and work together on files and media, rather than only storing them
privately.

## Name

**Khetm** comes from Ancient Egyptian **ḫtm** (𓋩𓅓𓉐), meaning a tightly
sealed box, a vault, or a sealed storehouse. The name reflects the idea of
a trusted place where valuable things are kept, sealed, and shared on the
owner's terms.

## Origin

Khetm is forked from
[Open Drive](https://github.com/aboudeif/open-drive), an open-source,
self-hosted file drive released under the Apache License 2.0. Khetm is
an independent project with its own direction; it is not a release of
Open Drive, and Open Drive continues as its own project.

Portions of Khetm's code were originally developed in Open Drive and
remain subject to their original Apache-2.0 terms. See
[`NOTICE`](NOTICE) for details. Khetm as a whole is licensed under the
GNU Affero General Public License v3.0 (AGPL-3.0); see
[License](#license) below.

## Current state

### Inherited from Open Drive (present today)

The inherited foundation is a self-hosted file drive, including:

- File and folder upload, browsing, and organization
- File sharing
- Comments
- Activity history / activity log
- File search
- Media views (such as Files, Images, Music, and Video)
- A Rust backend with a Leptos frontend
- SDKs and integration examples inherited from Open Drive, pending
  decisions on their direction within Khetm

### Not built yet

The following are part of the vision and are **not** implemented yet:

- Social profiles, feeds, following, or discovery
- Public or community sharing spaces
- Social collaboration features beyond the inherited file-drive
  capabilities listed above

There are no user statistics, hosted service, or production deployment
to report at this stage.

## Getting started

Build and run instructions are inherited from Open Drive and are being
adapted for Khetm. Until Khetm-specific instructions are published,
refer to the Open Drive repository linked above for the general shape
of the inherited codebase, and expect names, configuration, and
commands to change as the fork is rebranded and developed.

The first administrator is provisioned explicitly — the first
registrant is never silently made admin. Set `KHETM_ADMIN_EMAIL` and
`KHETM_ADMIN_BOOTSTRAP_TOKEN` (at least 32 characters) before first
registration and present the token when registering that email, or run
the server once with `--bootstrap-admin <email>` to promote an existing
account. See
[`docs/architecture/backend-core-wave1.md`](docs/architecture/backend-core-wave1.md).

## Upstream sync

Improvements from Open Drive can be merged into Khetm: Open Drive is
Apache-2.0, and Apache-2.0 code can be incorporated into an AGPL-3.0
project. This flow is one-way. Contributions made to Khetm under
AGPL-3.0 do **not** flow back into Open Drive, unless they are
separately licensed or covered by an agreement that permits it.

## Contributing

Contributions are welcome, but please read
[`CONTRIBUTING.md`](CONTRIBUTING.md) first. In particular, Khetm
requires agreement to its Contributor License Agreement
([`CLA.md`](CLA.md)) before a contribution can be merged.

## License

Khetm as a whole is licensed under the
[GNU Affero General Public License v3.0](https://www.gnu.org/licenses/agpl-3.0.html)
(AGPL-3.0). See the `LICENSE` file in this repository for the full
license text.

Portions originally from Open Drive remain under the Apache License
2.0; see [`NOTICE`](NOTICE). Nothing in this project claims that the
original Apache-2.0 code has been relicensed.

Contributors retain copyright in their contributions and agree to the
terms in [`CLA.md`](CLA.md), which allow the project maintainer to
distribute contributions under AGPL-3.0 and other licenses, including
proprietary licenses.
