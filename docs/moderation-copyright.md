# Moderation, copyright complaints & appeals

Mechanism is implemented (reports, queue, actions, appeals, audit
trail); this document is the operating procedure. It does not
invent an automatic policy where the owner has not set one.

## Roles in content
Owner (account that uploaded/controls the node), uploader,
original author, authorized distributor and contributor are
distinct and shown distinctly where known. A rights declaration
is the declarant's claim — it is **not** proof of legal ownership
and is never presented as such.

## Reporting
Any signed-in user can report 12 target kinds (file, folder,
library, user, post, post comment, file comment, live session,
live message, debate, debate argument, contribution) in
categories copyright / abuse / spam / privacy / other.
Copyright reports use structured intake: claimant name, claimant
contact, original work, evidence URL. Claimant contact is
moderation-only data and is never shown to the reported user.

## Handling procedure
1. **Intake**: report lands in the admin moderation queue
   (`/moderation` UI). Copyright claims are acknowledged to the
   claimant contact where provided.
2. **Review**: a moderator checks the target, its provenance and
   rights declaration, and the evidence. A claim alone does not
   decide the outcome; neither does a declaration.
3. **Action**: dismiss, restrict (content blocked for everyone
   but admins, immediately), remove (soft-delete), restore, or
   suspend the account. Every action is recorded in
   `moderation_actions` and the audit log with moderator, target
   and note.
4. **Outcome notice**: the affected owner receives a
   `moderation.outcome` notification (no claimant data). The
   claimant is informed of the outcome through their contact
   channel where provided.
5. **Counter-notice / appeal**: the affected owner may appeal
   (`/appeals`); one open appeal per target. A moderator decides;
   approval reverses the latest reversible action. The appellant
   receives a `moderation.appeal` notification. Appeal decisions
   are audited like other actions.

## Evidence & provenance expectations
Claimants should identify the original work, their right to act
for it, and where the allegedly infringing copy is (target link
plus evidence URL). Uploaders should keep their own provenance
(source notes, original-author attribution, license) on the
content page — contributions and rights declarations exist for
exactly this. Moderators record what evidence they relied on in
the action note; private evidence is not published.

## Repeat infringement
There is **no automatic repeat-infringement policy** (no
strike counter, no auto-suspension): inventing one without the
owner's decision would be a policy change disguised as code.
Until the owner sets one, repeat cases are handled manually
through the same queue, with the audit trail providing the
history. When a policy is set, record it here with its exact
thresholds and notice steps before implementing any automation.

## Privacy in moderation
Moderation views show moderators what they need (target,
reporter category, evidence) and no more. Claimant contact,
reporter identity beyond need-to-know, and private content of
uninvolved users are not exposed through outcome notices,
appeals, or public pages.
