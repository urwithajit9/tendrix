# Landing page

**Status:** proposal and mockup, 2026-12-13. Not approved: the owner reviews the
[questions](#questions-for-the-owner) before anything goes public.
**Mockup:** [`site/`](../../site/). Open `site/index.html` in a browser; it needs
no build and no server.

## Why

Nothing explains Tendrix to somebody outside the project. The page has one job:
a visitor understands what makes Tendrix different, and leaves an address if
they want a kit when there is one.

| Visitor | Wants to know | Answered by |
|---|---|---|
| Has houseplants, travels | Will it flood my flat? | The working valve lease in the first screen |
| Runs Home Assistant | Is it local? Does it depend on a cloud? | "Built to fail with the water off", the Garden kit |
| Just wants pots watered | Is this overkill for me? | The line that points to clay spikes (DEC-026) |

## What is on it

1. **The lease, working.** Unplug the hub and the valve closes when the lease
   runs out; spill water and it locks out. It uses the spec's numbers: 90 s
   lease, renewed every 30 s.
2. Watch, Ask and Auto.
3. Four failures and what happens in each.
4. Terrarium results against a daily timer, labelled as simulation.
5. Sprout and Garden, with their true status.
6. Sign-up form. In the mockup it sends and stores nothing.

## Rules for the copy

- **Every claim traces to the spec or the README.** No testimonials, customer
  counts, certifications or delivery dates, because there are none.
- Simulation results always say they are simulations and keep the caveat about
  the generous timer.
- Never promise that a leak cannot happen. Say what the system does when one is
  detected.
- No prices until the owner sets them. The targets in spec 03 and
  the private market notes are not offers.

## Technology

Plain HTML, CSS and JavaScript: one page does not need a framework or a build.
It lives in this repository because repositories are split by toolchain
(DEC-021) and this has none. It loads nothing from other sites, so it needs no
cookie banner.

Hosting: Caddy already fronts Canopy (DEC-015) and can serve the folder as
static files. It should still be a separate site block, so that a Canopy outage
does not take the page down with it, or the other way round.

## Steps to go live

| # | Step | Who | Done when |
|---|---|---|---|
| 1 | Review the mockup and answer the questions | 👤 | Answers recorded in `DECISIONS.md` |
| 2 | Trademark search for the name (DEC-009) | 👤 | Result recorded |
| 3 | Domain and DNS (with P3-T12) | 👤 | Resolves to the VPS |
| 4 | Sign-up endpoint, or remove the form | 🤖 | Double opt-in, rate limit, one-click delete, tests first |
| 5 | Privacy notice | 🤖 draft, 👤 approves | Linked beside the form |
| 6 | Logo, social preview image, real font | 🤖 + 👤 | In `site/` |
| 7 | Caddy site block, cache and security headers | 🤖 | CSP allows only the page's own files |
| 8 | Accessibility and speed check | 🤖 | Keyboard and screen-reader pass; Lighthouse 95+ |

## Questions for the owner

1. **Go public before there is a kit?** Recommended: yes, as "in development",
   once the name is cleared.
2. **Collect email addresses?** This creates duties under privacy law (GDPR and local equivalents).
   Recommended: launch without the form, add it with step 4.
3. **Show prices?** Recommended: no.
4. **Keep the line that recommends clay spikes to people who do not need
   Tendrix?** Recommended: yes; it is the position DEC-026 already takes.
5. **Languages?** Recommended: English first, one more language second.

## Checked

In Chromium at 1280, 1000 (dark) and 390 px: no sideways scroll, no script
errors, no external requests. With the hub connected the lease never falls
below 60 s; unplugged, the valve closes at 0 and stays closed; after a leak it
stays closed until it is reset. Not checked: Safari, Firefox, a screen reader.
