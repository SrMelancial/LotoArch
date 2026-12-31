# LotoArch

Software for the **LOTO OSC482F** USB oscilloscope on Linux and Windows: a graphical window, a command line and an MCP server
(for Claude and other AI assistants). No kernel driver, no root and no vendor software. The USB protocol was reverse engineered
and is documented in [docs/protocol-osc482.md](docs/protocol-osc482.md).

This is an independent project, not affiliated with LOTO.

**Tested with the real device on Arch Linux only.** The Windows and Ubuntu builds pass the automated tests with a simulated
device, but have not been used with an OSC482F yet. If you try them, please report how it went in an issue.

![Window](docs/screenshot.png)

> **Before connecting a probe**
> - The input range is **±5 V** (±50 V with a 10x probe). A 100 V bus needs a 100x or differential probe.
> - The probe ground is the **computer ground**. Never connect it to a live point, such as a motor phase.

## Download

Ready-made packages are in [Releases](https://github.com/SrMelancial/LotoArch/releases/latest).

### Windows 10 and 11 (64-bit)

Download `lotoarch-…-windows-x64.zip`, extract it and run `lotoarch.exe`. The device needs the **WinUSB** driver: if LOTO's
official software already works, you are set; otherwise install it with [Zadig](https://zadig.akeo.ie) for device `8102:8102`.
More details in [packaging/README-WINDOWS.txt](packaging/README-WINDOWS.txt). In the commands below, use `.\lotoarch.exe`
instead of `lotoarch`.

### Ubuntu 22.04 or newer (64-bit)

Download `lotoarch_…_amd64.deb` and, in the download folder:

```bash
sudo apt install ./lotoarch_*_amd64.deb
```

The package installs the USB permission rule. If the device was already plugged in, reconnect the cable.

### Arch Linux

Download `lotoarch-…-x86_64.pkg.tar.zst` and, in the download folder:

```bash
sudo pacman -U lotoarch-*-x86_64.pkg.tar.zst
```

The same package recipe is in [packaging/aur/PKGBUILD](packaging/aur/PKGBUILD).

### Build from source (any Linux)

Needs `rust` 1.88 or newer (`sudo pacman -S rust`).

```bash
./install.sh
```

It installs to `~/.local/bin`, with a menu entry. If the USB permission is missing, the script tells you what to do.

## How it works

A background service is the only process that talks to the device. CLI, MCP and window are all its clients, at the same time:
you can watch in the window what the assistant is measuring. The service starts by itself, quits after 10 minutes with nobody
connected and reconnects if the cable comes out.

## Names of tools and arguments

The interface is available in English and Portuguese, but **tool names, argument names and JSON fields are Portuguese words** and
do not change with the language. `lotoarch help` does not exist: use `lotoarch ajuda`. The main ones:

| Tool | Meaning | Tool | Meaning |
|---|---|---|---|
| `ajuda` | help | `medir` | measure |
| `estado` | status | `espectro` | spectrum |
| `configurar` | configure | `decodificar` | decode |
| `auto` | auto setup | `imagem` | image |
| `unica` | single shot | `salvar` | save |
| `gerador` | signal generator | `calibrar` | calibrate |
| `idioma` | language | `janela` | window |

`canal` = channel, `escala` = scale, `tempo` = time base, `nivel` = level, `borda` = edge. `lotoarch ajuda <tool>` explains
every argument in your language.

## Two acquisition modes

The device has no hardware trigger and little memory, so there are two modes, chosen by `tempo.escala` (time per division) and
always shown:

| | Continuous | Burst |
|---|---|---|
| When | above 4 µs/div | up to 4 µs/div |
| Sample rate | up to 4 MS/s | 48 MS/s |
| Capture | up to 64 million samples per channel | 42.7 µs |
| Trigger | looks at every sample: no event escapes | sees only 0.4 % of the time |
| Good for | rare faults, start-up, PWM, long captures, UART | edges and dead time of a repeating signal |

## Command line

```bash
lotoarch auto
```
```bash
lotoarch configurar A.ponta=10 A.escala=5 tempo.escala=20us trigger.fonte=A trigger.nivel=6
```
```bash
lotoarch medir canal=A medidas=freq,duty,vpp,subida
```

- Numbers accept SI prefixes: `500m`, `20us`, `4M`. Voltages and scales already include the probe factor.
- `--json` returns everything as JSON. Exit code: 0 ok, 1 measurement error, 2 wrong usage.
- When something cannot be measured you get the **reason**, never a made-up number. Clipping and sample loss become warnings.
- Measurement definitions: [docs/measurements.md](docs/measurements.md).

Dead time of a half bridge (A = high-side gate, B = low-side gate):

```bash
lotoarch configurar tempo.escala=1us trigger.fonte=A trigger.borda=descida trigger.nivel=5
```
```bash
lotoarch medir canal=A canal_b=B medidas=atraso_ds capturas=100
```

Wait for a rare fault (a pulse shorter than 2 µs):

```bash
lotoarch configurar tempo.escala=50us trigger.tipo=pulso trigger.condicao=menor trigger.tempo_max=2us trigger.modo=normal
```
```bash
lotoarch unica espera=60
```

## MCP

```bash
claude mcp add --scope user lotoarch -- lotoarch mcp
```

If `lotoarch` is not in your `PATH` (on Windows, for instance), use the full path to the program.

These are the same tools as in the command line. `imagem` returns the screen as a picture.

## Window

`lotoarch` opens the window. F1 shows the shortcuts. Wheel = time, Ctrl+wheel = V/div, draggable flags, right button = menu.
The **gear** (Ctrl+,) has language, interface size, trace, grid and the folder for images and CSV files.

| On the graph | FFT (V key) | XY (X key) |
|---|---|---|
| Wheel | zooms frequency at the pointer | zooms both axes |
| Ctrl+wheel | amplitude per division | vertical only |
| Shift+wheel | pans in frequency | horizontal only |
| Drag | moves both axes; markers snap to peaks | moves; cursors are draggable |
| Double click | auto scale | auto scale |
| Right button | linear or log axes (dBV, dBm, dBµV), signal, window, samples, average, max hold, markers, harmonics, save | scales, swap axes, trace, grid, cursors, persistence, save |

With the FFT on in continuous mode, the window asks for 64k samples per capture (61 Hz bins at 4 MS/s), adjustable in the menu.

## Language

English (default) or Portuguese, from the gear or with:

```bash
lotoarch idioma lingua=pt
```

It applies to the window, the command line and MCP.

## Accuracy

8 bits: each step is 1/256 of the range (about 40 mV at ±5 V). The factory ranges differ by up to 5 % from each other; for
better accuracy, calibrate the range in use:

```bash
lotoarch calibrar canal=A acao=zero
```
```bash
lotoarch calibrar canal=A acao=ganho tensao=3.300
```

## Development

```bash
cargo test
```

The tests use a simulated device, and `--simular` does the same in the program. With the OSC482F plugged in and a 1 kHz, 0 to
1 V square wave on channel B:

```bash
cargo test --test device -- --ignored --nocapture
```

Pushing a `v*` tag to GitHub tests, packages for Windows, Ubuntu and Arch Linux and publishes to Releases.

## License

[MIT](LICENSE).
