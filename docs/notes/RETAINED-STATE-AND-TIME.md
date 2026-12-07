# Retained messages, cursors and the time inside them

*Three bugs in one week shared a root: state that outlives the context it was
made in, and a timestamp that was either missing, invented, or refreshed by
something that had no business refreshing it. Two of them would have stopped a
garden being watered while every service reported itself healthy.*

---

## The rule

> **A message that outlives its connection must carry the time it was true.
> Nothing downstream may restamp it.**

An MQTT retained message is delivered to every later subscriber, including one
that connects a week afterwards. The subscriber cannot tell how long it sat
there. So the age that matters has to be *inside* the message, and every hop
has to pass it through untouched.

---

## How it went wrong, three times

### 1. The receiver invented the time (HUB-027)

`cambium-svc` stored the weather outlook as `(outlook, now)` — its own receive
time — and `seed::decide::WeatherOutlook` has no timestamp field at all. The
six-hour staleness rule therefore measured *how long Cambium had held the
message*, not how old the forecast was.

`hub/weather` is retained, so **every Cambium restart re-stamped whatever was
sitting there as fresh**. A forecast from a Canopy that went quiet last week
reads as current. `RainExpected` is a hold, so a stuck "rain expected" stops
watering indefinitely.

### 2. The conversion invented the time, and two wrongs cancelled

`From<WeatherOutlook> for v1::WeatherOutlook` filled in `at: 0`, because the
domain type has no timestamp and a `From` has nowhere to get one. So every
outlook claimed to be from 1970 — and the receiver ignored the claim and
substituted its own clock.

**Fixing either half alone would have broken the system**, which is why it
survived. The impl is deleted rather than corrected: one that can only invent
a field should not exist. `Bus::publish_weather` takes `at` as an argument now,
and `Incoming::weather()` returns `(outlook, Option<Ts>)` so "stated no time"
is distinguishable from "1970".

### 3. The publisher would have refreshed it hourly (P3-T09)

The obvious weather worker — fetch hourly, publish what you have — restamps a
cached forecast every hour onto a retained topic. Same bug, one layer up, and
it would have undone the fix above.

So: **an outage publishes nothing, and an unchanged forecast publishes
nothing.** The retained message keeps its own time. That is the whole of
P3-T09's second Done-when box.

### Two guards that follow from the same rule

- **Refuse a timestamp from the future.** `Ts::since` saturates at zero, so a
  forecast dated ahead of the clock never ages — it is fresh until the clock
  catches up. Five minutes of skew is ordinary between two machines; beyond
  that it is a wrong clock. Enforced in both `pollen::weather` and
  `cambium-svc`.
- **Refuse a timestamp that is absent.** HUB-027 is a rule about age, and an
  outlook that cannot be aged cannot be shown to be fresh.

---

## The cursor half of the same problem

Exactly-once delivery across a crash is the same question asked about position
instead of time, and its failures look different: **not a wrong answer, a
silent stall.** The hub stays up, reports healthy, and stops uploading. Rings
keeps every reading, so nothing is lost and nothing complains.

Found in one week, all in `pollen::replay` and `pollen::link`:

| Mistake | What it looks like from outside |
|---|---|
| Advance the cursor when a batch is **queued**, not when the broker takes it | A restart at the wrong moment loses a day of history |
| Read a second batch while one is unconfirmed | A second copy of the *same* readings — nothing moved the cursor |
| A lost connection leaves batches nobody will confirm | Reconnects fine, uploads nothing ever again |
| An empty backlog still records a batch in flight | "Nothing to send", for ever, with a full database behind it |
| A cursor that can move **backwards** | A batch drained from the backfill re-uploads everything after it |
| The uplink rebuilt per connection | An alarm raised during an outage is dropped the moment the socket is |
| The uplink **not** cleared of replay batches per connection | Every reading on the wire twice |

The last two are opposite and both correct: a replay batch is dropped because
Rings still has it; an event is kept because **nothing else does**.

### Rules that fell out

1. **The cursor moves after the broker takes the batch, never before.**
   `Replay::top_up` and `Replay::sent` are two calls for exactly this reason.
2. **A high-water mark must refuse to go backwards.** `set_reading_cursor` is
   monotonic, because "advance to the last row of the batch" is the obvious
   thing for a caller to write and is wrong when the batch came from the
   backfill.
3. **A time-ordered cursor cannot see a row written behind it.** FW-003 lets a
   device hold twelve unsent readings and send them later, so
   `reading_backfill` queues those on write.
4. **Ask "is it ready?" before taking work out of a queue**, never after.
   `Uplink::poll` forgets what it hands over; there is nowhere to put it back.
5. **Two writers need a busy timeout, stated not inherited.** Pollen advances
   the cursor while `tendrix-rings` records readings. WAL serialises writers;
   without a timeout the loser gets `SQLITE_BUSY`, which marks a sent batch as
   unsent and Canopy receives it twice. sqlx's default already covered it —
   it is now explicit, with a test that fails if it is zero.

---

## What to look for in review

- Does this state outlive the connection, process or subscription that made
  it? If so, where is its timestamp, and who could overwrite it?
- If the upstream source goes away, does anything **republish** a cache? That
  is the bug above.
- For anything with a cursor: what happens if the process dies between the
  publish and the record? Both orders are reachable; only one loses data.
- Does a failure here produce a wrong value, or a quiet stop? Quiet stops need
  a test of their own — no assertion on the data can see them.
