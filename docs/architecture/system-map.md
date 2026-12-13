# Khetm — System Map

```
crates/frontend (Leptos WASM)
        |  HTTP/JSON
crates/server (Axum)
  routes/  account, auth, files, shares, comments, activity, search,
           media, notifications, favorites, playlists, classifications,
           compression, tus, system, api_v1
  middleware, rate_limit, csrf, envelope
        |
crates/core (open-drive-core)
  services/  files, shares, grants, comments, activity, search,
             notifications, versions, favorites, playlists,
             classifications, media, video, compression, extraction,
             dashboard, auth_service, jobs/job_handlers, tus
  auth, audit, calendar, config, db, error, hash, jobs, storage, types
        |
SQLite (SQLx migrations 0001–0034) + blob storage
```

## Target domains (logical, not microservices)
Identity & Auth · Profiles · Content · Sharing · Permission Evaluation ·
Libraries/Membership/Sections · Social Graph · Posts/Comments/Reactions ·
Live · Debates · Contributions · Activity · Feed · Search · Notifications ·
Moderation & Trust.

Content graph (files/folders/repositories/libraries/sections/references/
versions/contributions) and social graph (users/follows/memberships/posts/
comments/reactions/activities/debates/live) stay separate; the permission
system connects them. File ownership never depends on library membership.
