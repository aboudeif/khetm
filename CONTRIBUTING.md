# Contributing to Khetm

Thank you for your interest in Khetm. Khetm is at an early,
experimental foundation stage: it is forked from
[Open Drive](https://github.com/aboudeif/open-drive) and is being
developed toward a social network for sharing media/files and
collaborating on them. Social features are not built yet, so please
check the project's current direction before starting large work.

## Contributor License Agreement (required)

Khetm is licensed under AGPL-3.0, and every contribution must be
covered by the Khetm Contributor License Agreement
([`CLA.md`](CLA.md)) **before it can be merged**. In short, you keep
copyright in your contribution and grant the project maintainer broad
rights to distribute it under AGPL-3.0 and other licenses, including
proprietary licenses. Please read `CLA.md` in full before contributing.

To record your agreement (placeholder mechanism, to be confirmed by
the maintainer), either:

- add a `Signed-off-by: Your Name <your-email>` line to each commit in
  your pull request; or
- state clearly in your pull request that you have read and agree to
  the Khetm CLA for your contribution.

Pull requests without recorded CLA agreement will be held until
agreement is recorded.

## Issues

- Search existing issues before opening a new one.
- For bugs, describe what you expected, what happened, and the steps
  to reproduce it, including relevant versions and environment details.
- For feature ideas, describe the problem you want to solve, not only
  the proposed solution. Because Khetm's social features are still
  being designed, discussing larger ideas in an issue first is strongly
  recommended.

## Pull requests

1. Fork the repository and create a branch for your change.
2. Keep each pull request focused on one change.
3. Follow the existing code style of the files you touch; where the
   inherited codebase already has conventions (formatting, naming,
   structure), match them rather than introducing new ones.
4. Add or update tests for behavior you change, and make sure the
   existing test suite passes before requesting review.
5. Update documentation when your change affects behavior, setup, or
   public interfaces.
6. Record your CLA agreement as described above.
7. Describe in the pull request what changed, why, and how you tested
   it.

## Relationship with Open Drive (upstream sync)

Khetm was forked from Open Drive (Apache-2.0). Improvements from Open
Drive can be merged into Khetm, because Apache-2.0 code can be
incorporated into an AGPL-3.0 project. This flow is **one-way**:
contributions made to Khetm under AGPL-3.0 do not flow back into Open
Drive unless they are separately licensed or covered by an agreement
that permits it.

If your change is a general file-drive improvement that also belongs
in Open Drive, consider proposing it to Open Drive directly under its
terms, in addition to (or instead of) Khetm. If you are unsure where a
change belongs, ask in an issue first.

Please preserve existing license and attribution notices in files you
modify, including notices relating to Open Drive.

## Code style and testing

- Match the style of the surrounding inherited code (Rust backend,
  Leptos frontend) and use the project's configured formatters/linters
  where available.
- Avoid unrelated reformatting in the same pull request as a behavior
  change.
- New behavior should come with tests; bug fixes should ideally
  include a test that fails without the fix.
- Do not commit secrets, credentials, or personal data.

Specific commands for building, formatting, linting, and testing are
inherited from Open Drive and are being adapted for Khetm; they will be
documented here once confirmed.

## Reporting security issues

> **Placeholder:** A dedicated security contact/reporting channel for
> Khetm has not been set up yet.

Please do not open a public issue for a suspected security
vulnerability. Until a private reporting channel is published here,
contact the project maintainer privately through the repository's
available private channels (for example, GitHub's private
vulnerability reporting if enabled on the repository) and allow time
for a fix before public disclosure.
