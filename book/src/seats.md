# Seats

A **seat** is a physical place at the tabletop — where a user stands
and which orientation their content takes. A **seat session** is one
application's owned roster of seats. Who sits there — display name,
player color, rights — stays in your domain; the daemon only knows the
place and its anchor.

![Seats](img/seats.svg)

## `TableTopSeat`

| Field | Type | Meaning |
|-------|------|---------|
| `id` | `SeatId` | Stable, globally unique, never reused |
| `name` | `SeatName` | App-facing name, unique within its session |
| `session` | `SeatSessionName` | Owning session |
| `owner` | `Owner` | Application claim — mirrors the session owner |
| `marker` | `Option<PatternId>` | Anchoring figure profile — `None` = virtual seat |
| `tangible` | `Option<TangibleId>` | Currently bound marker instance |
| `pose` | `SeatPose` | `TableSide` + edge `Fraction` + free-angle orientation |

## Marker-backed vs. virtual

- **Marker-backed** (`marker: Some`): the seat anchors to the tracked
  tangible matching that profile — `pose` re-derives from it every
  frame. Put a "player 1" figure down and the seat follows it around
  the table edge.
- **Virtual** (`marker: None`): the pose stays application-provided —
  a fixed position your app manages itself.
- **`Absent`**: a marker-backed seat whose tangible vanished keeps its
  last pose until the marker returns or the app removes the seat — the
  roster doesn't flicker when somebody picks their token up.

## Ownership

Seat sessions follow the registration rules: `claimSeatSession` binds
the named session to your owner (idempotent for the same owner,
rejected for a foreign one); `releaseSeatSession` or disconnect cleanup
drops the session *with all its seats*. Only the session owner may
`addSeat`, `updateSeat`, `removeSeat` — other apps see the roster
read-only.

## Events

| `EventKind` | When |
|-------------|------|
| `SEAT_ADDED` / `SEAT_REMOVED` | roster membership changed |
| `SEAT_UPDATED` | an anchored seat's marker-derived pose changed |
| `SEAT_MARKER_BOUND` / `SEAT_MARKER_ABSENT` | marker tangible bound or lost |
| `SEAT_SESSION_CLAIMED` / `SEAT_SESSION_RELEASED` | ownership changed |

## With floating-board

Seats are the bridge to per-user UI: `floating-board`'s `Seat`/
`SeatLayout`/`rotate_to_next_occupied_seat` consume exactly the
`TableSide` + `Fraction` pose the daemon reports — subscribe to seat
events, feed the board roster, and passing cards to users becomes
position-driven instead of configured
([floating-board book](https://smearor.github.io/floating-board-rs/)).
