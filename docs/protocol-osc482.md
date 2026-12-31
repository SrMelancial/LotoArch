# LOTO OSC482F USB protocol

Worked out on 2026-12-31. Each item says where it came from:

- **[M]** measured on the device, with a 1 kHz, 50 %, 0 to 1 V square wave on channel A;
- **[W]** read from the official Windows program V24.02.15 (decompiled `OSC482.exe` and disassembled `USBInterFace.dll`);
- **[S]** LOTO SDK manual V3.3 (2021/09/29);
- **[?]** hypothesis, not yet confirmed.

The vendor binaries used as source material are not part of this repository.

## Device

- USB `8102:8102`, manufacturer "OS21112", product "OSC482", no serial number, 480 Mbit/s [M].
- Not a serial port: interface 0 of vendor class (0xFF), with no kernel driver bound to it [M].
- Endpoints [M]: 0x04 bulk OUT 512; **0x82 interrupt IN 1024, interval 1**; 0x86 and 0x88 bulk IN 512.
- Samples come out of **0x82** [W, M]. Endpoint ceiling: 1024 bytes × 8000/s = 8.192 MB/s.
- Use of endpoints 0x04, 0x86 and 0x88: none in the official program [W].

## Commands

Every order is a control read transfer [W, M]:

| bmRequestType | bRequest | wValue | wIndex | wLength |
|---|---|---|---|---|
| 0x80 | command | parameter | 0 | 1 (answer byte) |

| Command | Parameter | Effect | Source |
|---|---|---|---|
| 0x33 | 0 | start acquisition | W, M |
| 0x34 | 0 | stop acquisition | W, M |
| 0x94 | see "Sample rates" | sample rate | W, S, M |
| 0x22 | see "Ranges" | channel A range | W, S, M |
| 0x23 | see "Ranges" | channel B range | W, S |
| 0x24 | 8 = DC, 0 = AC | channel A coupling | W, S, M |
| 0x25 | 1 = DC, 0 = AC | channel B coupling | W, S |
| 0x84 then 0x81 | 0 | channel B as oscilloscope | W, S |
| 0x84 then 0x82 | 0 | channel B as logic analyzer, one bit per channel | W, S |
| 0x90 | address | read one calibration byte | W, S, M |
| 0x26 | 0 = on, 1 = off | LED | W |
| 0x83 / 0x84 | pin 0 to 3 | I/O pin as input / output | W |
| 0x81 / 0x82 | pin 0 to 3 | output high / low | W |
| 0x80 | pin 0 to 3 | read pin | W |
| 0x70 to 0x73, then 0x74 | DDS words | generator frequency | W |
| 0x60 / 0x61 / 0x62 | 0 | generator waveforms 0 / 1 / 2 (0x60 = sine, 0x62 = square; 0x61 is probably triangle [?]) | W |
| 0xC7 | 1, 1, 0 | sent along with 0x60, 0x61 and 0x62 | W |
| 0x2C | 0 | generator off | W |
| 0x75, then 0x76 to 0x79 | time bytes | PWM output | W |

**There is no trigger command**: on the OSC482 the trigger is done by the program, on the samples [W, S].

**Do not send commands outside this list.** The official program has a factory calibration screen; an unknown command may
write to the calibration memory.

## Data

One byte per sample, interleaved channels: A, B, A, B… [W, S, M]. Packets carry no counter or header, so a loss is silent: it
has to be prevented, and an empty transfer queue detected on the computer side.

## Sample rates

| Code | Rate per channel | Measured behavior (15 s) [M] |
|---|---|---|
| 0x10 | 48 MS/s (advertised as "50M") [W] | **bursts only**: 2048 contiguous samples (42.7 µs), then holes |
| 0x06 | 4 MS/s | continuous, 14,994 periods without loss |
| 0x05 | 2.4 MS/s | continuous, no loss |
| 0x07 | 500 kS/s | continuous, no loss |
| 0x01 | 2.4 MS/s | **loses** about 500 samples every 1 MiB (0.218 s) |
| 0x11 | 240 kS/s | **loses** about 34 samples every 1 MiB (2.18 s) |

- Use only **0x06, 0x05 and 0x07** in continuous mode; lower rates are obtained by software decimation.
- The official program uses 0x01 and 0x11 on its normal screen. The loss is in the firmware (regular, every 1 MiB).
- 4 MS/s takes 8.0 of the endpoint's 8.192 MB/s: it needs a deep transfer queue. 32 transfers of 64 KiB were used.
- A single synchronous transfer fails at 8 MiB on Linux (`LIBUSB_ERROR_NO_MEM`, `usbfs_memory_mb` = 16); 4 MiB works.
- The first read after a rate change brings stale FIFO data: discard it.
- The 48 MS/s figure has **not been measured yet** (1 kHz is no use in a 42.7 µs window): check with 100 kHz to 1 MHz.

### Bursts at 48 MS/s

- Sequence that yields 2048 contiguous samples: `0x34`, `clear_halt(0x82)`, `0x33`, read 4096 bytes. Gave 100 bursts/s [M].
- Repeating only `0x33` gives 333 bursts/s, but with discontinuities inside the burst [M]: do not use.
- **A fixed pace hides the signal:** at exactly 100 bursts/s a 1 kHz signal locked in phase and none of 100 bursts caught an
  edge [M]. The same holds for 20 kHz PWM. Randomize the interval between bursts.

## Ranges and calibration

Voltage = (byte − zero) × (span / 255) × (gain × 2 / 255), with `zero` and `gain` read with 0x90.

| Range | Span | A: 0x22 | B: 0x23 | zero A / B | gain A / B |
|---|---|---|---|---|---|
| ±5 V | 10 V | 0x02 | 0x02 | 0x01 / 0x02 | 0x03 / 0x04 |
| ±2.5 V | 5 V | 0x06 | 0x12 | 0x0E / 0x0F | 0x08 / 0x0B |
| ±1 V | 2 V | 0x00 | 0x00 | 0x14 / 0x15 | 0x06 / 0x07 |
| ±500 mV | 1 V | 0x04 | 0x10 | 0x12 / 0x13 | 0x09 / 0x0C |
| ±250 mV | 500 mV | 0x08 | 0x20 | 0x10 / 0x11 | 0x0A / 0x0D |
| ±100 mV | 200 mV | 0x10 | 0x40 | 0xA0 / 0xA1 | 0x2A / 0x2D |

- The SDK lists 0x02 for ±1 V on channel A. That is its mistake: the program sends 0x00 [W] and measurement confirms it [M].
- Channel B ±1 V zero: if the byte read is ≤ 100, add 90; otherwise use the ±5 V zero [W]. On this unit, 42 + 90 = 132.
- "2 V/div" in the official program is only a zoom of the ±5 V range: the input does not reach ±10 V [W].

Bytes read from this unit (A / B) [M]:

| Range | zero | gain |
|---|---|---|
| ±5 V | 140 / 132 | 173 / 173 |
| ±2.5 V | 141 / 135 | 140 / 142 |
| ±1 V | 141 / 42 | 150 / 151 |
| ±500 mV | 142 / 134 | 120 / 121 |
| ±250 mV | 144 / 137 | 138 / 139 |
| ±100 mV | 149 / 145 | 155 / 158 |

Vpp of the same signal, DC coupled, per range [M]:

| Range | Vpp | 1 LSB |
|---|---|---|
| ±5 V | 1.011 V | 53.2 mV |
| ±2.5 V | 0.990 V | 21.5 mV |
| ±1 V | 0.960 V | 9.2 mV |

The ranges differ by up to 5 %, more than 1 LSB explains between ±2.5 V and ±1 V. To measure amplitude with confidence a user
calibration against a known reference voltage is needed.

## Verified afterwards (2026-12-31)

- Channel B with signal: ranges, coupling and calibration correct.
- Continuous 4 MS/s with half of the 16 cores busy: 13,375 triggers in about 13.4 s of a 1 kHz signal, no gaps.
- 16 million consecutive samples (4 s) without loss.
- Generator and logic analyzer commands: the device accepts them and acquisition stays correct afterwards. **The generator
  output waveform and the logic inputs with a signal have not been measured yet.**

## Still to verify

- The real 48 MS/s rate (needs a known 100 kHz to 1 MHz signal).
- Generator and PWM output; logic analyzer inputs with a signal.
- Whether intermediate rates exist (8, 16 and 24 MS/s): the HScope app advertises them, the official program does not use them.
