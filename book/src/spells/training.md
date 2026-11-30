# Spell Training

`TrainSpell` captures a gesture by example — draw it three times and
the daemon derives the template strokes and the corridor. Like tangible
training, measuring beats authoring geometry by hand.

## Flow

```bash
# GraphQL / D-Bus / MCP / CLI:
trainSpell(name: "pentagram")                    # GraphQL
train_spell("pentagram")                         # D-Bus / MCP
tangible-objects-cli spells train pentagram      # CLI
```

1. **Three repetitions**: each armed episode's strokes are recorded as
   one candidate set; progress is reported live.
2. **Template**: the *first* episode's strokes become the reference
   polylines (normalized: origin at the first point).
3. **Corridor**: the worst per-stroke deviation across repetitions
   × 1.3, floor 5 mm — a corridor just wide enough for how *you* draw.
4. **Registration**: the finished `Spell` registers **persistently** —
   it lands in `spells.d/` and reloads at startup.

## Choosing the arming

`TrainSpell` takes an `arming` selector — `free`, `start-spot`,
`exclusive-zone`, `five-finger-tap` or `tangible-chord` plus the
parameter (region, pattern or hand) the model needs
([Arming](arming.md)). The trained spell inherits it; `null` means
`free`.

## GUI training

`GuiMode::SpellTraining` is the interactive path: a dedicated card with
name, arming selector, repetition progress and completion status — the
engine runs live underneath, so you see the strokes land as you draw
([GUI](../gui.md)).

## Tuning afterwards

- The derived corridor is a starting point — `spells_visible` mode
  renders live trajectories and per-stroke Fréchet scores against the
  corridor, including near-misses.
- Tighten the corridor for gestures that must be deliberate; widen it
  for sloppy quick strokes. `scale_invariant` absorbs drawing-size
  variation without widening the corridor.
