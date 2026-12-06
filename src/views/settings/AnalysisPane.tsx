/** Analysis presets retain high-precision beat placement and key detection. */
import { useTranslation } from "@/i18n";
import { BEFORE_SPACING_BARS, BPM_RANGES, CUES_BEFORE, DEFAULT_DROP_OPTIONS, MEMORY_EVERY_BARS } from "@/lib/preferences";
import { usePreferencesContext } from "@/store/usePreferences";
import styles from "./Preferences.module.css";
import { Section, Select, Toggle } from "./controls";

export type AnalysisTab = "track";

export const ANALYSIS_TABS: readonly { id: AnalysisTab; label: string }[] = [
  { id: "track", label: "Track Analysis" },
];

export function AnalysisPane(_: { tab: AnalysisTab }) {
  const { preferences, update } = usePreferencesContext();
  const t = useTranslation();
  const auto = preferences.analysis.auto;
  const drop = preferences.analysis.dropOptions ?? DEFAULT_DROP_OPTIONS;
  const setDrop = (patch: Partial<typeof drop>) => update("analysis", { dropOptions: { ...drop, ...patch } });
  return (
    <>
    <Section title="Track Analysis">
      <p className={styles.analysisIntro}>Choose how tracks are analysed and how much processing power to use.</p>
      <div className={styles.analysisField}>
        <Select label="Analysis mode" caption="Analysis mode" plain value={preferences.analysis.mode}
          choices={[{ value: "rekordbox", label: "Rekordbox · Normal" },
            { value: "rbxport", label: "RBXport (for Electronic Music)" }]}
          onChange={mode => update("analysis", { mode })} />
        <p aria-live="polite">{preferences.analysis.mode === "rekordbox"
          ? "Normal mode: one constant tempo for the whole track, with high-precision beat placement and key detection."
          : "Aligns beats to kick drums, uses musical phrase changes to find the first beat of each bar, and detects tempo changes and key."}</p>
      </div>
      <div className={styles.analysisField}>
        <Select label="BPM Range" caption="BPM Range" plain preserveChoiceLabels value={preferences.analysis.bpmRange}
          choices={BPM_RANGES.map(range => ({ value: range, label: range }))}
          onChange={bpmRange => update("analysis", { bpmRange })} />
      </div>
      <div className={styles.analysisField}>
        <Select label="Tracks analysed at once" caption="Tracks analysed at once" plain value={String(preferences.analysis.concurrentTracks)}
          choices={[1, 2, 3, 4].map(n => ({ value: String(n), label: `${n} ${n === 1 ? "track" : "tracks"}${n === 3 ? " (default)" : ""}` }))}
          onChange={value => update("analysis", { concurrentTracks: Number(value) })} />
        <p>Lower this if analysis affects playback. More tracks at once uses more processing power.</p>
      </div>
      <div className={styles.analysisSwitch}>
        <Toggle label="Automatic analysis" checked={auto} onChange={(enabled) => update("analysis", { auto: enabled })} />
        <p>Analyse tracks as soon as they are imported into the collection.</p>
      </div>
      <div className={styles.analysisSwitch}>
        <Toggle label="Add memory cue at first beat" checked={preferences.analysis.firstBeatCue}
          onChange={(firstBeatCue) => update("analysis", { firstBeatCue })} />
        <p>Adds a memory cue on the first beat of the beat grid, unless the track already has one there.</p>
      </div>
    </Section>
    <Section title="Drop Cues">
      <div className={styles.analysisSwitch}>
        <Toggle label="Detect drops and add cues" checked={preferences.analysis.dropCues}
          onChange={(dropCues) => update("analysis", { dropCues })} />
        <p>While analysing, finds the drops, sets a hot cue on each and adds the memory cues below. Cues already on the track are kept.</p>
      </div>
      <div className={styles.analysisField}>
        <Select label="Sensitivity" caption="Sensitivity" plain value={drop.sensitivity}
          choices={[{ value: "low", label: "Low · only the surest drops" },
            { value: "normal", label: "Normal (default)" },
            { value: "high", label: "High · more drops, more mistakes" }]}
          onChange={sensitivity => setDrop({ sensitivity })} />
        <p>Trained on 211 tracks with their drops marked by hand. Higher finds more drops, and more false ones. Fix a wrong one on the deck with Tag Drop or Re-detect. Drop memory cues are coloured aqua.</p>
      </div>
      <div className={styles.analysisField}>
        <Select label="Hot cues per track" caption="Hot cues per track" plain value={String(drop.hotCues)}
          choices={[1, 2, 3, 4, 5, 6, 7, 8].map(n => ({ value: String(n), label: `${n} (${"ABCDEFGH".slice(0, n)})${n === 4 ? " · default" : ""}` }))}
          onChange={value => setDrop({ hotCues: Number(value) })} />
        <p>The strongest drops get the first free pads, in time order.</p>
      </div>
      <div className={styles.analysisField}>
        <Select label="Memory cue every" caption="Memory cue every" plain preserveChoiceLabels value={String(drop.memoryEveryBars)}
          choices={MEMORY_EVERY_BARS.map(n => ({ value: String(n), label: n === 0 ? "off" : `${n} bars${n === 16 ? " · default" : ""}` }))}
          onChange={value => setDrop({ memoryEveryBars: Number(value) })} />
        <p>Counted from the first downbeat, so they land on the phrases.</p>
      </div>
      <div className={styles.analysisField}>
        <Select label="Cues before each drop" caption="Cues before each drop" plain preserveChoiceLabels value={String(drop.cuesBefore)}
          choices={CUES_BEFORE.map(n => ({ value: String(n), label: n === 0 ? "off" : `${n}${n === 2 ? " · default" : ""}` }))}
          onChange={value => setDrop({ cuesBefore: Number(value) })} />
        <p>Memory cues ahead of each drop, for cueing the build-up. With 2 at 16 bars apart they sit 16 and 32 bars before the drop.</p>
      </div>
      <div className={styles.analysisField}>
        <Select label="Bars between them" caption="Bars between them" plain preserveChoiceLabels value={String(drop.beforeSpacingBars)}
          choices={BEFORE_SPACING_BARS.map(n => ({ value: String(n), label: `${n} bars${n === 16 ? " · default" : ""}` }))}
          onChange={value => setDrop({ beforeSpacingBars: Number(value) })} />
        <p>A track holds 10 memory cues at most, so the drops and their build-ups come first and the cues every N bars fill what is left.</p>
      </div>
      <div className={styles.analysisSwitch}>
        <Toggle label="Memory cue on each drop" checked={drop.memoryOnDrops}
          onChange={(memoryOnDrops) => setDrop({ memoryOnDrops })} />
        <p>Mirrors every hot cue as a memory cue, as in the tracks you tag by hand.</p>
      </div>
    </Section>
    {/* rekordbox's Preferences > Analysis > Key Analysis, off by default. */}
    <Section title={t("Key Analysis")}>
      <div className={styles.analysisSwitch}>
        <Toggle label={t("Write the value to the ID3 tag")} checked={preferences.analysis.writeKeyTag}
          onChange={(writeKeyTag) => update("analysis", { writeKeyTag })} />
        <p>{t("Store the detected key in the ID3 tag.")}</p>
      </div>
    </Section>
    </>
  );
}
