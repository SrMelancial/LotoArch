# Automatic measurements

The names below are the keys accepted by `medir`. When a measurement cannot be made, the answer is the reason, not a number.

## Levels

- Thresholds: **lower 10 %, middle 50 %, upper 90 %** of the way from base to top.
- **Top and base** are the most frequent level of the upper and lower half of the signal. Without a flat level (sine,
  triangle), the maximum and minimum are used.

## Vertical

| Key | Definition |
|---|---|
| `vmax`, `vmin`, `vpp` | highest sample, lowest sample, difference |
| `vtopo`, `vbase`, `vamp` | top, base, top − base |
| `vsup`, `vmeio`, `vinf` | voltage of the upper, middle and lower thresholds |
| `vmedia`, `vmedia_ciclo` | mean over the span, or over whole periods |
| `vrms`, `vrms_ca`, `vrms_ciclo` | RMS, RMS without the DC component, RMS over whole periods |
| `sobressinal`, `pre_sinal` | (max − top) / amplitude and (base − min) / amplitude, in % |
| `area`, `area_ciclo` | sum of sample × sample interval, over the span or one period |

## Time and counting

| Key | Definition |
|---|---|
| `periodo`, `frequencia` | between like edges at the middle threshold, averaged from first to last |
| `subida`, `descida` | rise time (10 to 90 %) and fall time (90 to 10 %) |
| `largura_pos`, `largura_neg` | positive and negative pulse width at the middle threshold |
| `duty`, `duty_neg` | pulse width / period, in % |
| `tvmax`, `tvmin` | instant of the maximum and minimum, relative to the trigger |
| `bordas_subida`, `bordas_descida` | number of rising and falling edges |
| `slew_subida`, `slew_descida` | 80 % of the amplitude / rise or fall time |

## Between two channels (delay and phase)

`atraso_ss`, `atraso_dd`, `atraso_sd`, `atraso_ds` are delays; `fase_ss`, `fase_dd`, `fase_sd`, `fase_ds` are phases. The two
letters are the edge of A and of B: `s` rising (*subida*), `d` falling (*descida*). Delay = time of B − time of A, so it is
positive when B comes later. Each edge of A is paired with the closest edge of B. Phase = delay / period of A × 360°.
