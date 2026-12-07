# 19. Controller input as state at a fixed rate

Date: 2026-12-07

## Status

Accepted

## Context

The prototype in `prototypes/webrtc/` measured an iPhone in a WLAN talking
to a wired host (results in its README):

- A phone that sends only when something changes lets its radio doze. Round
  trips stall for 100–460 ms several times a minute, packets get lost, and a
  lost packet on the reliable channel costs another 250–350 ms until it is
  sent again.
- A phone that sends 50 times a second had a quarter of the stalls, shorter
  ones, and lost 3 of 14 039 messages; 4 came out of order.
- Safari ran a 60 Hz `setInterval` at 50 Hz.

The game sees input as events, `{ player, control, value }`, in each tick
([game interface](../games/interface.md)).

## Decision

- The phone sends the whole state of its controls on the unreliable,
  unordered channel at a fixed rate, all the time, changed or not. The rate
  follows the display's frames (`requestAnimationFrame`), at most 60 a
  second. Every message carries a sequence number.
- Axes and sliders send their value. Buttons send a counter that goes up on
  every press and a flag whether they are held, so a press survives lost
  messages.
- gangway drops messages older than the newest it has seen from that phone.
  Once per tick it turns the newest state into events for the game: a value
  that changed, a press for each step of a counter. The game's interface
  stays as it is.
- When a phone's messages stop, gangway holds its last state; it does not
  extrapolate. After a timeout the player counts as gone (the timeout is set
  with the game's lifecycle, [ADR 20](0020-games-started-by-players-at-the-display.md)).
- The reliable channel carries what is not urgent: joining and leaving,
  lobby, state from the game to the controller.

## Consequences

- Input costs about 50 small packets a second per phone, in exchange for a
  radio that stays awake; battery cost not measured yet.
- A lost message costs one frame, about 20 ms, instead of a retransmission.
- Rare stalls of 100–200 ms remain; games have to cope with them.
- A press shorter than a tick still reaches the game, through the counter.
