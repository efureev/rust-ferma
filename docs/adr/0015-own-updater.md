# ADR-0015. An updater of its own instead of Sparkle

[Русский](0015-own-updater.ru.md) · **English**

Status: accepted, 2026-12-08. Changes NFR-SEC-5: one network request, the release check, which can be turned off.

## Context
Ferma was updated by hand: download the zip from GitHub and replace the app. A user learned of a new release only by
going to look. The update has to cost the window nothing (priorities: memory, idle, sessions), ask before installing,
and never install what Ferma did not build.

## Decision
A small program `ferma-update` in the bundle, next to `ferma`, does all of it with the tools of macOS: `curl` for
the GitHub API and the download, `shasum`, `ditto`, `codesign`, `spctl`, `PlistBuddy`. Commands:

- `check`: one request for the latest release; the answer is one line of JSON (`newer`, `current`, `unsigned`,
  `error`).
- `install`: download the zip and its `.sha256`, check the sum, unpack, check that the app is signed with a Developer ID
  certificate of the team of the running app and accepted by Gatekeeper, that it is `dev.ferma.Ferma` of the offered version; put it next to the
  app as `.Ferma-X.Y.Z.app`. Progress and the result are lines of JSON.
- `swap`: wait until the window has quit (the end of its stdin, which the window holds: no polling), rename the old
  app aside and the new one in its place (one disk, so a rename), the old one to the Trash (deleted when the Trash
  will not take it), start the new app. A failure is noted and told at the next start of Ferma.

Downloads go over https only (http only to this machine, for the check of a whole update). `FERMA_UPDATE_TEAM`, which
the tests use and which skips Gatekeeper, works in a debug build only; `FERMA_UPDATE_API` and `FERMA_UPDATER` work in
every build, and what they bring must still pass every check.

The window starts `check` through `taskpolicy -b` on a thread of its own 10 s after the start and, when it comes to
the front, once an hour (once a day until 2026-12-23: the owner wants to hear of a release the same day); no timer. Ferma → Check for Updates… (FR-UPD-2) runs the same `check` at once. It offers the
release in a message with Update and Skip This Version; the skipped version and the time of the last check are kept in
`~/Library/Application Support/Ferma/update-state`, not in the settings. Update runs `install`, then starts `swap` and
quits without ending sessions; the new window takes them over from `fermad` (FR-SES-10).

## Consequences
The window gains no dependency and no network code; `ferma-update` has no dependencies and is about 0.6 MB. A build
without a Developer ID (a build of one's own) checks nothing. A release must carry `Ferma-X.Y.Z.zip` and its
`.sha256`, as `scripts/bundle.sh` makes them. An app the user cannot write over (another owner) gets an error and the
release page.

## Rejected options
- Sparkle: an Objective-C framework of about 3 MB with an XPC service, its own feed (appcast) and EdDSA keys, a
  second signature to keep; its UI is a window of its own, not the message of Ferma.
- The check inside the window: network code, TLS and JSON in the process that must stay small and idle.
- Homebrew only: not everyone uses it, and it does not tell the user that a release is out.
- Update without asking: the user asked to decide.
