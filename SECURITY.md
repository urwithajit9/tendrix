# Security Policy

Tendrix controls water valves and pumps in people's homes, so we take security
reports seriously.

## Supported versions

Tendrix is pre-1.0. Only the latest released version receives security fixes.
Older releases are not patched; upgrade to the latest release.

We have not yet committed to a fixed security-update support period for any
version. When we do, it will be documented here.

## Reporting a vulnerability

Please report vulnerabilities privately. Do not open a public issue or pull
request for them.

Use GitHub's private vulnerability reporting for this repository:
<https://github.com/urwithajit9/tendrix/security/advisories/new>

Include what you found, the affected component (for example the hub, the
firmware, Canopy or an app), the version or commit, and steps to reproduce.

## What to expect

These are goals, not guarantees:

- We aim to acknowledge your report within a few working days.
- We aim to give you an assessment and a plan within a couple of weeks.
- We will keep you informed while the issue is worked on, and we will credit
  you in the advisory if you want us to.

## Scope

In scope:

- The hub (Heartwood, Cambium, Vein, Rings, Pollen and the other hub services)
- Firmware for the Stem devices
- Canopy, the cloud service
- The mobile and web apps

Safety model: Heartwood is the only path to a valve or pump. Nothing else may
open one, and no remote command bypasses Heartwood's limits. A report that
shows a way to open a valve or pump without going through Heartwood is treated
as a high-priority safety issue, not only a security one.

Out of scope: problems in third-party software that are not caused by how
Tendrix uses it (report those to the upstream project), and issues that need
physical access to a device the reporter already controls.

## Dependencies and releases

- Dependencies are checked in CI with `cargo deny` (licences, advisories and
  sources) on every change.
- CI produces a CycloneDX software bill of materials (SBOM) for the Rust
  workspace alongside the build artifacts. Attaching it to tagged releases is
  not yet automated.
- Secrets are never logged, and `trowel bundle` redacts keys, tokens and
  Wi-Fi passwords.
