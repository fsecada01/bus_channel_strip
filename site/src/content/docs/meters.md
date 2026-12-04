---
title: Meters and Graphs
description: Level meters, the METERS and EARS ONLY switches, and the graph each module draws of its own settings.
---

None of this changes the audio. The meters and graphs run only while the plugin window is open.

Under global `BYPASS`, `IN` and `OUT` show the signal passing through. The module meters and the audio in the graphs fall silent, since no module is running.

## IN and OUT meters

A tall meter sits beside the `IN` fader and another beside the `OUT` fader. `IN` reads after the input trim, so it shows what hits the first module. `OUT` reads after the output gain.

| Part | Behaviour |
|---|---|
| Peak | Sample peak, left and right. Falls 26 dB in 3 s |
| RMS | 600 ms integration. A sine reads the same on RMS and peak (AES-17) |
| Peak hold | The highest peak of the last 10 s. Click the meter to hold it for good; click again to clear it |
| Over counter | Counts runs of samples at or above 0 dBFS. Click the bottom line to clear it |

### Scales

The scale button in the header steps through dBFS, K-20, K-14 and K-12. It changes only how the meters are numbered.

| Scale | 0 mark | Amber | Red |
|---|---|---|---|
| dBFS | 0 dBFS | above -18 | above -6 |
| K-20 | -20 dBFS | above 0 | above +4 |
| K-14 | -14 dBFS | above 0 | above +4 |
| K-12 | -12 dBFS | above 0 | above +4 |

The K scales follow Bob Katz's K-System. Calibrating your monitor level is still done on your monitor controller.

## Module card meters

Each card except Dynamic EQ shows the level going into the module and coming out of it. Some add a third reading:

| Module | Extra reading |
|---|---|
| ButterComp2 | `GR`, gain reduction |
| Punch | `CLIP`, how much the clipper took off. The transient shaper is not counted |
| Haas | `CORR`, stereo correlation of the output, from -1 to +1 |

## METERS and EARS ONLY

- **`METERS`** on a card hides or shows that card's meters and curves.
- **`EARS ONLY`** in the header hides every meter, curve and graph, including `IN` and `OUT`. Turning it off brings back what each card had before.

Both are saved with the session, as is the meter scale.

The Dynamic EQ card has no `METERS` button. `EARS ONLY` hides the trigger bars in its back view.

## Module graphs

Press **`GRAPH`** on a card to open its graph beside it. The card's knobs stay usable, and the picture follows them, even with no audio playing.

| Module | What the graph shows |
|---|---|
| API5500 EQ, Pultec EQ | The EQ curve of your settings, with the audio spectrum in grey behind it. The Pultec tube stage is not part of the curve |
| ButterComp2 | Output level against input level, with a dot for the audio. It is measured with a steady tone, so attack and release do not show |
| Transformer | The saturation shape and the harmonics it adds, measured with a 1 kHz tone at -6 dBFS |
| Punch | The clipping curve, and a drum hit before and after the module |
| Haas | How wide each frequency comes out, with the live stereo correlation |

One graph is open at a time. It closes when you press `GRAPH` again, `×` or `Esc`, when you press on another card or `EXIT FOCUS`, when you change the zoom or resize the window, and when its card moves, is hidden or leaves the rack.

Dynamic EQ has no `GRAPH` button either: its [back view](/bus_channel_strip/modules/dynamic_eq/) already has the spectrum. [Sheen](/bus_channel_strip/modules/sheen/)'s back view shows its EQ curve, the audio spectrum and its meters without a button.
