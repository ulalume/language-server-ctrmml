The entries of each table, in display order. `## <key>` starts an entry, and
its label and inserted text are the key unless they are given. `{op}` makes
one entry for each FM operator.

# meta_keywords

## #title
insert: "#title "
detail: Song title.

Set the song title. Embedded in the compiled VGM/ROM header and shown in the license editor.

Example:
  #title Overture

## #composer
insert: "#composer "
detail: Original composer.

Set the original composer name. For original works this is the author of both the music and the MML program. For transcriptions/arrangements, this is the original music composer (not the MML programmer).

Example:
  #composer J.S. Bach

## #programmer
insert: "#programmer "
detail: MML programmer.

Set the name of the person who wrote the MML program. Use this when the MML programmer differs from the original composer (e.g. transcriptions and arrangements). When #programmer is present, the license editor treats the work as a transcription.

Example:
  #programmer yourname

## #author
insert: "#author "
detail: Song metadata.

## #date
insert: "#date "
detail: Song metadata.

## #comment
insert: "#comment "
detail: Song metadata.

## #platform
insert: "#platform "
detail: Choose the Mega Drive playback mode.

Choose the Mega Drive playback mode.

`megadrive` uses raw VGM DAC stream playback, keeps VGM smaller, and does not support PCM mixing or PCM volume.

`mdsdrv` simulates the MDSDRV PCM driver, adding PCM mixing and PCM volume, but using coarse PCM pitch steps.

## #option
insert: "#option "
detail: Sets platform options.

Set platform compatibility options. `noextpitch` disables extended pitch envelopes for older MML files.

## #group
insert: "#group "
detail: MDSDRV song group.

Set the MDSDRV/ROM song group. Use `bgm` for music and `se` for sound effects.

## #game
insert: "#game "
detail: Song metadata.

## #composerj
insert: "#composerj "
detail: Song metadata.

## #license
insert: "#license "
detail: License information.

Specify the license for this work.

Examples:
  #license CC BY-SA
  #license CC BY-NC-SA (program only)
  #license All Rights Reserved

When the composer and programmer differ, add `(program only)` to indicate the license covers only the MML program.

## #timesig
insert: "#timesig "
detail: Time signature for piano roll.

Set the time signature for piano-roll measure and beat lines.
Use `no` to hide measure lines and disable bar-line fill.
Invalid values fall back to 4/4.

Examples:
  #timesig 3/4
  #timesig 6/8
  #timesig no

# platform_values

## megadrive
detail: Mega Drive / Genesis

Use raw VGM DAC stream playback for PCM. VGM stays smaller and works well for VGM/XGM-style workflows, but PCM mixing and PCM volume control are not available here.

## mdsdrv
detail: MDSDRV sound driver

Simulate the MDSDRV PCM driver. PCM software mixing and PCM volume control are available, but PCM pitch is quantized to coarse driver steps.

# option_values

## noextpitch
detail: Disable extended pitch envelopes

Disable extended pitch envelopes for compatibility with older MML files.

# timesig_values

## 3/4
detail: Three beats per measure.

Show piano-roll measure lines in 3/4.

## 4/4
detail: Four beats per measure (default).

Show piano-roll measure lines in 4/4.

## 5/4
detail: Five beats per measure.

Show piano-roll measure lines in 5/4.

## 6/8
detail: Six eighth-note beats per measure.

Show piano-roll measure lines in 6/8.

## no
detail: No measure lines.

Hide piano-roll measure lines (beat grid remains). Also disables the `|` bar-line rest fill.

# group_values

## bgm
detail: Background music group.

Marks this song as BGM for MDSDRV/ROM grouping.

## se
detail: Sound effect group.

Marks this song as SE for MDSDRV/ROM grouping.

# instrument_types

## pcm
insert: "pcm "
detail: PCM sample instrument

PCM samples are defined as instruments. The first parameter is the path to the sample, relative to the MML file. The sample rate from the WAV file is used. If the WAV file has more than one channel, only the first (left) channel is used.

    @30 pcm "path/to/sample.wav"

PCM samples can be played on channels `F`, `K`, and `L`. PCM uses the panning setting from FM channel 6 (`F`), and FM output on that channel is muted while PCM is playing.

## fm
insert: "fm "
detail: FM synthesis instrument

FM instruments are defined with ALG (algorithm), FB (feedback), and four operators (OP1-OP4). Each operator has: AR (attack rate), DR (decay rate), SR (sustain rate), RR (release rate), SL (sustain level), TL (total level), KS (key scale), ML (multiplier), DT (detune), and SSG (SSG-EG).

    @1 fm
    ; ALG FB
        3   0
    ;  AR  DR  SR  RR  SL  TL  KS  ML  DT SSG
       31   0  19   5   0  23   0   0   0   0 ; OP1
       31   6   0   4   3  19   0   0   0   0 ; OP2
       31  15   0   5   4  38   0   4   0   0 ; OP3
       31  27   0  11   1   0   0   1   0   0 ; OP4

To enable AM for an operator, add 100 to the SSG-EG value.

## psg
insert: "psg "
detail: PSG envelope instrument

PSG instruments (envelopes) are defined as a sequence of values. 15 is the maximum volume and 0 is silence.

    @10 psg 15>10 /

Use `>` to slide from one value to another (no space around `>`). Use `:` to set the length of each value in frames. Use `/` to set the sustain position or `|` to set the loop position. Without them, the note stops when the envelope ends.

    @13 psg 15 14 / 13>0:7
    @14 psg 0>14:7 | 15 10 5 0 5 10

Note: there must be no space between values and the `>` or `:` commands.

## 2op
insert: 2op   ${1:2}   ${2:5}   ${3:5}   ${4:4}   ${5:4}   ${6:0}
detail: 2-operator FM instrument

Create a derived FM instrument from an existing FM patch by changing OP1-OP4 multiply ratios (ML) and adding a transpose. The result is still a normal FM instrument, so the audible operator pairs depend on the base patch's algorithm and levels.

Use this with base patches designed as two 2-operator stacks.

    ;         @ ML1 ML2 ML3 ML4 TRS
    @24 2op   2   5   5   4   4   0 ; n+4
    @25 2op   2   4   4   3   3   5 ; n+5

# at_meta

## @<num>
insert: ${1:num}
detail: Instrument definition

Define an instrument table. Use this for FM, PSG, PCM, or 2op instruments. The body depends on the selected instrument type.

## @M<num>
insert: M${1:num}
detail: Pitch envelope

Define a pitch envelope table. Use `M<num>` in a track to apply it; `M0` disables it.

# rate_offset

## rate=
label: rate=<num>
insert: rate=${1:<num>}
detail: Override the sample rate.

Override the sample rate of a PCM instrument. By default the sample rate specified in the WAV file is used. In `mdsdrv` mode, the closest possible sample rate in ~2.2 kHz steps will be selected.

    @30 pcm "path/to/sample.wav" rate=8000

## offset=
label: offset=<num>
insert: offset=${1:<num>}
detail: Adjust the start position.

Adjust the start position of a PCM instrument, skipping the specified number of samples from the beginning.

    @30 pcm "path/to/sample.wav" offset=4000

# commands

## notes
label: cdefgabh
insert: c
detail: Insert notes.

Insert notes. You can optionally add a duration after each note; otherwise the current `l` value is used.

Use `+`, `-`, or `=` after the note letter to add a sharp, flat, or natural. In normal mode, `h` is the same pitch as `b` (B natural).

Examples: `c4`, `f+8`, `b-16`, `h`, `c:12`.

In drum mode, `a`..`h` no longer mean pitches. They become 0..7 and call drum macro tracks from the current `D` base index.

A trailing `.` after a duration is a dotted note: it multiplies the duration by 1.5. Multiple dots stack (e.g. `c4..` is `c4` × 1.75).

## r
label: r<duration>
insert: r${1:duration}
detail: Insert a rest.

Insert a rest. You can optionally add a duration after `r`; otherwise the current `l` value is used.

Examples: `r4`, `r8.`, `r:12`.

Like notes, numeric durations are based on the current whole-note length set by `C`.

## o
label: o<1..8>
insert: o${1:1..8}
detail: Set octave.

Set octave. In normal melodic tracks, notes below `o1 c` or above `o8 a` may fail ROM export.

## l
label: l<duration>
insert: l${1:duration}
detail: Set default duration.

Set default duration, used if not specified by notes, rests, `R` or `~` commands.

## Q
label: Q<1..8>
insert: Q${1:1..8}
detail: Quantize.

Quantize. Used to set articulation. Note length is `param / 8`. For example, `Q4` makes notes half length, and `Q8` keeps full length.

## q
label: q<1..8>
insert: q${1:1..8}
detail: Set early release.

Set early release. This makes notes release before their full written length, which can make phrases feel more detached or percussive.

Unlike `Q`, which keeps only a fraction of the note, `q` subtracts a small amount from the end of each note. Higher values release earlier. If the early release would be too large, it is clamped so the note still has at least 1 tick of sounding time.

A simple way to think about it: `Q4` makes a note play for about half its length, while `q4` keeps the note mostly full length but lets go a little early.

## s
label: s<ticks>
insert: s${1:ticks}
detail: Set shuffle.

Set shuffle. The specified number of ticks will be added to the the next note, rest or tie, then subtracted from the next.

## C
label: C<ticks>
insert: C${1:ticks}
detail: Set whole-note length in ticks.

Set the whole-note length in ticks. The default is 96.

This changes how numeric durations are interpreted: `c4`, `l8`, `r16` and similar values are calculated from this base. Example: with `C96`, `c4` = 24 ticks. With `C192`, `c4` = 48 ticks.

Use this only when you need a non-standard timing base. `:ticks` durations are not affected. BPM calculation currently assumes `C96`, so other values may make tempo readouts inaccurate.

## R
label: R<duration>
insert: R${1:duration}
detail: Reverse rest.

Reverse rest. This subtracts the value from the previous note or rest.

## t
label: t<bpm>
insert: t${1:bpm}
detail: Set tempo (BPM).

Set tempo in BPM. This is global to all channels.

## T
label: T<value>
insert: T${1:value}
detail: Set tempo (native).

Set tempo using the platform's native timer values. This is global to all channels.

## v
label: v<0..15>
insert: v${1:0..15}
detail: Set volume.

Set volume.

## V
label: V<0..127>
insert: V${1:0..127}
detail: Set volume (fine).

Set volume (fine), or modify volume (fine) depending on parameter range.

Note: `0` is maximum volume; higher values attenuate (the parameter maps to the YM2612 TL register convention).

## V
label: V<-128..+127>
insert: V${1:-128..+127}
detail: Modify volume (fine).

Set volume (fine), or modify volume (fine) depending on parameter range.

Note: `0` is maximum volume; higher values attenuate (the parameter maps to the YM2612 TL register convention).

## p
label: p<-128..127>
insert: p${1:-128..+127}
detail: Set panning.

Set panning.

Panning using the `p` command is only allowed for FM channels and the accepted range is 0-3. Bit 1 enables the right channel, bit 2 enables the left channel.

## k
label: k<-128..127>
insert: k${1:-128..+127}
detail: Set transpose.

Set transpose. Default behavior is the same as the `_` command.

## K
label: K<-128..127>
insert: K${1:-128..+127}
detail: Set detune.

Set detune.

## M
label: M<0..255>
insert: M${1:0..255}
detail: Set pitch envelope.

Set the pitch envelope number for this track. Use a table defined with `@M<num>`. `M0` disables the pitch envelope.

## G
label: G<0..255>
insert: G${1:0..255}
detail: Set portamento.

Set the portamento table for this track. Use a table defined with `@<num>` for portamento data. `G0` disables portamento.

## D
label: D<0..255>
insert: D${1:0..255}
detail: Set drum mode.

Enable drum mode and set its base index. `D0` disables drum mode. In drum mode, notes `a`..`h` become 0..7 and call macro tracks starting at the base index. The called macro runs up to its first note, and that note uses the duration from the calling track.

## L
detail: Loop point.

Set loop point (segno). If this is present, playback resumes at this point when the end of the track is reached. This is set per channel / track.

## (
detail: Volume down.

Volume down. Decrease coarse volume by 1, or by the following number if provided.

## )
detail: Volume up.

Volume up. Increase coarse volume by 1, or by the following number if provided.

## ^
detail: Tie.

Tie. Extends duration of previous note.

## &
detail: Slur.

Slur. Used to connect two notes (legato).

## \=
label: \=<delay>,<volume>
insert: \=${1:delay},${2:volume}
detail: Echo macro setup.

Set echo macro parameters. The first value is how many notes or rests to backtrack, and the second is the volume reduction for the echoed note. Use this with coarse volume (`v`); the value is subtracted from the current volume.

## \
label: \<duration>
insert: \${1:duration}
detail: Echo note.

Insert an echo note using the parameters previously set by `\=`. The duration follows the same rules as other note lengths.

## _
label: _<-128..127>
insert: _${1:-128..+127}
detail: Set transpose.

Set transpose.

## __
label: __<-128..127>
insert: __${1:-128..+127}
detail: Set relative transpose.

Set relative transpose.

## _{
label: _{<key signature>}
insert: _{${1:key signature}}
detail: Set key signature.

Set key signature. The default is C major / A minor with no sharps or flats.

Examples: `_{D}` sets D major, `_{c}` sets C minor, `_{+cfg}` sharpens C/F/G without clearing the current signature, `_{-b}` flats B, and `_{=f}` makes F natural while keeping the rest of the current signature.

## >
detail: Octave up.

Increase the current octave by 1.

## <
detail: Octave down.

Decrease the current octave by 1.

## [
label: [ ]
insert: [ ]
detail: Repeat block.

Repeat block. `[` starts the block and `]` ends it. Add `/` inside the block to mark the section skipped on the last repetition.

## ]
label: [ ... ] end
detail: Repeat bracket end.

End of a loop block. The matching `[` starts the repeated section.

## /
detail: Repeat break / conditional separator.

Inside `[ ... ]`, marks the section skipped on the last repetition. Inside `{ ... }`, separates per-track alternatives.

## {
label: { / }
detail: Conditional block.

Conditional block. `{` starts the block and `}` ends it. When multiple tracks are selected, each `/`-separated branch is assigned in channel order.

## }
label: { ... / ... } end
detail: Conditional block end.

End of a conditional block. Use `/` inside the braces to separate the per-track branches.

# help_only_commands

## +
detail: Sharp accidental.

Use `+` after a note letter to make that note sharp. This overrides the current key signature for that note.

## -
detail: Flat accidental.

Use `-` after a note letter to make that note flat. This overrides the current key signature for that note.

## =
detail: Natural accidental.

Use `=` after a note letter to force a natural. This overrides the current key signature for that note.

# platform_commands

## _
label: _<-128..127>
insert: _0
detail: Set transpose.

Set transpose.

## __
label: __<-128..127>
insert: __0
detail: Set relative transpose.

Set relative transpose.

## _{
label: _{<key signature>}
insert: _{c}
detail: Set key signature.

Set key signature. The default is C major / A minor with no sharps or flats.

Examples: `_{D}` sets D major, `_{c}` sets C minor, `_{+cfg}` sharpens C/F/G without clearing the current signature, `_{-b}` flats B, and `_{=f}` makes F natural while keeping the rest of the current signature.

## fm3
label: fm3 <mask>
insert: fm3 0000
detail: FM3 special mode.

Mega Drive / MDSDRV command. Enable FM3 special mode for selected operators. Mask order is OP4 OP3 OP2 OP1, so 0001=OP1 and 0011=OP1+OP2. Use 1111 to disable special mode. Each bit assigns that operator to this track's independent pitch control. Usually combine C with helper tracks such as MNOP; I and L can also be used.

## lfo
label: lfo <0..3> <0..7>
insert: lfo 0 0
detail: Hardware LFO.

Set hardware LFO AM sensitivity (first) and PM sensitivity (second). These sensitivity settings are per channel. The hardware LFO rate itself is shared globally.

## lforate
label: lforate <0..9>
insert: lforate 0
detail: Hardware LFO rate.

Set hardware LFO rate. 0 disables; 1..9 increase speed (last two are much faster). This is global to all channels.

## carry
detail: Macro carry mode.

Mega Drive / MDSDRV command. Keep macro track position after new notes. Use at the start of a macro track.

## mode
label: mode <0..2>
insert: mode 0
detail: PSG noise mode.

PSG noise mode for channel `J`.

`mode 0` uses the chip's normal noise register. Notes do not behave like a normal scale here: only the low 3 bits are used, selecting one of eight noise settings.

0 = periodic noise, fixed clock (divider 512)
1 = periodic noise, fixed clock (divider 1024)
2 = periodic noise, fixed clock (divider 2048)
3 = periodic noise, source = tone 3
4 = white noise, fixed clock (divider 512)
5 = white noise, fixed clock (divider 1024)
6 = white noise, fixed clock (divider 2048)
7 = white noise, source = tone 3

`mode 1` uses tone channel `I` as the frequency source for white noise, so `J` follows PSG3 pitch. Controlling both channels can conflict.

`mode 2` uses tone channel `I` as the frequency source for periodic noise.

## pcmmode
label: pcmmode <2..3>
insert: pcmmode 2
detail: PCM playback mode.

Mega Drive / MDSDRV command. Select PCM mixing mode: 2 = 2-channel PCM up to 17.5 kHz, 3 = 3-channel PCM up to about 13 kHz. In `mdsdrv` this matches the ROM driver. In `megadrive` it changes the simulator / VGM DAC playback mode.

## pcmrate
label: pcmrate <1..8>
insert: pcmrate 1
detail: PCM sample rate.

Mega Drive / MDSDRV command. Change PCM pitch in temporary 1..8 steps until the next instrument change. In `mdsdrv`, these are the driver's coarse PCM pitch steps.

## write
label: write <register> <data>
insert: write 00 00
detail: Direct register write.

Write YM2612 FM registers directly. Aliases: dtml*, ksar*, amdr*, sr*, slrr*, ssg*, fbal (use operator number for *). The effect is temporary until the next instrument change. In `megadrive` / VGM this becomes raw YM2612 register writes. XGM / XGM2 converters generally preserve the usual FM operator/channel register range used by these aliases, but arbitrary unrelated YM writes may not survive conversion.

## fbal
label: fbal <value>
insert: fbal 00
detail: Feedback / Algorithm.

Override feedback and algorithm. Value = (FB << 3) | ALG. Temporary until next instrument change.

## tl{op}
label: tl{op} <value>
insert: tl{op} 0
detail: TL operator {op}.

Set total level. Supports +/- for relative. OP{op}. Temporary until next instrument change.

## dtml{op}
label: dtml{op} <value>
insert: dtml{op} 00
detail: DT/MUL operator {op}.

Override detune and multiplier. Value = (DT << 4) | MUL. OP{op}. Temporary until next instrument change.

## ksar{op}
label: ksar{op} <value>
insert: ksar{op} 31
detail: KS/AR operator {op}.

Override key scale and attack rate. Value = (KS << 6) | AR. OP{op}. Temporary until next instrument change.

## amdr{op}
label: amdr{op} <value>
insert: amdr{op} 00
detail: AM/DR operator {op}.

Override AM enable and decay rate. Value = (AM << 7) | DR. OP{op}. Temporary until next instrument change.

## sr{op}
label: sr{op} <value>
insert: sr{op} 0
detail: Sustain rate operator {op}.

Override sustain rate (0..31). OP{op}. Temporary until next instrument change.

## slrr{op}
label: slrr{op} <value>
insert: slrr{op} 00
detail: SL/RR operator {op}.

Override sustain level and release rate. Value = (SL << 4) | RR. OP{op}. Temporary until next instrument change.

## ssg{op}
label: ssg{op} <value>
insert: ssg{op} 0
detail: SSG-EG operator {op}.

Override SSG-EG mode (0..15). OP{op}. Temporary until next instrument change.

# fm_params

## ALG
label: Algorithm (0..7)
insert:

## FB
label: Feedback (0..7)
insert:

## AR
label: Attack Rate (0..31)
insert:

## DR
label: Decay Rate (0..31)
insert:

## SR
label: Sustain Rate (0..31)
insert:

## RR
label: Release Rate (0..15)
insert:

## SL
label: Sustain Level (0..15)
insert:

## TL
label: Total Level (0..127)
insert:

## KS
label: Key Scale (0..3)
insert:

## ML
label: Multiple (0..15)
insert:

1 is normal, 2 is 2x, 3 is 3x, 0 is 0.5x.

## DT
label: Detune (0..7)
insert:

## SSG
label: SSG-EG
insert:

SSG-EG type: 0..7, enabled: +8, AM enabled: +100.

## TRS
label: Transpose (-24..24)
insert:

# two_op_params

## @
label: FM Instrument Number
insert:

FM instrument number to duplicate.

## ML1
label: OP1 Multiple (0..15)
insert:

1 is normal, 2 is 2x, 3 is 3x, 0 is 0.5x.

## ML2
label: OP2 Multiple (0..15)
insert:

1 is normal, 2 is 2x, 3 is 3x, 0 is 0.5x.

## ML3
label: OP3 Multiple (0..15)
insert:

1 is normal, 2 is 2x, 3 is 3x, 0 is 0.5x.

## ML4
label: OP4 Multiple (0..15)
insert:

1 is normal, 2 is 2x, 3 is 3x, 0 is 0.5x.

## TRS
label: Transpose (-24..24)
insert:

Transpose in semitones (-24..24).

# psg_values

## |
label: PSG envelope loop position

Set the loop point inside this PSG envelope. Playback jumps back here when the envelope reaches the end.

## /
label: PSG envelope sustain position

Set the sustain point inside this PSG envelope. Sustain keeps the envelope around this point while the note is held.

## l:<length>
label: PSG envelope default step length

Set the default length in frames for the following PSG envelope values on this definition line.

## <value>><value>
label: PSG envelope slide

Slide from one PSG volume value to another. `value>target:length` slides over the given number of frames.

## <value>:<length>
label: PSG envelope hold

Keep this PSG volume value for the specified number of frames.

## <value>
label: PSG envelope volume

PSG instruments are sequences of volume values. `15` is loudest, `0` is silence. Use `>` for slides, `:` for frame length, `|` for loop, and `/` for sustain.

## other
label: PSG envelope

PSG instruments are sequences of volume values. `15` is loudest, `0` is silence.
Use `>` for slides, `:` for frame length, `|` for loop, and `/` for sustain.
