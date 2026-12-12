import type {
  FlagCounts,
  Filters,
  FlagFilter,
  IsoFilter,
  Order,
  PickFilter,
  QualityCounts,
  QualityFilter,
  ShutterFilter
} from "../lib/filters";
import { COLORS } from "../lib/marks";
import type { PickCounts } from "../lib/suggest";
import { t } from "../strings";

interface FilterBarProps {
  filters: Filters;
  counts: FlagCounts;
  /** The quick pass's progress and suggestions; its controls appear once photos are measured. */
  quality: QualityCounts;
  /** How many frames carry each of the scorer's tags; the tags appear once any does. */
  picks: PickCounts;
  shown: number;
  cameras: string[];
  lenses: string[];
  filtering: boolean;
  /** How many collections the shoot has, and whether their row is open. */
  collections: number;
  collectionsOpen: boolean;
  onCollections: (open: boolean) => void;
  selected: number;
  autoAdvance: boolean;
  onChange: (filters: Filters) => void;
  onReset: () => void;
  onAutoAdvance: (value: boolean) => void;
  onClearSelection: () => void;
}

const FLAGS: FlagFilter[] = ["all", "unflagged", "kept", "rejected"];
const PICKS: PickFilter[] = ["all", "best", "second", "unsure", "spare", "drop", "blurred"];

/** Culling filters: decision, stars, colour, camera facts, the quick sharpness pass, burst stacking. */
export function FilterBar(props: FilterBarProps) {
  const { filters, counts, onChange } = props;
  const set = <K extends keyof Filters>(key: K, value: Filters[K]) => onChange({ ...filters, [key]: value });

  return (
    <div className="filterbar">
      <div className="flag-tabs" role="tablist">
        {FLAGS.map((flag) => (
          <button
            key={flag}
            role="tab"
            className={`flag-tab is-${flag}`}
            aria-selected={filters.flag === flag}
            onClick={() => set("flag", flag)}
          >
            {t.filters[flag]}
            <span className="mono">{counts[flag].toLocaleString()}</span>
          </button>
        ))}
      </div>

      {props.picks.best + props.picks.second + props.picks.spare + props.picks.drop > 0 && (
        <div className="flag-tabs pick-tabs" role="tablist" title={t.filters.pickTitle}>
          {PICKS.map((pick) => (
            <button
              key={pick}
              role="tab"
              className={`flag-tab is-pick-${pick}`}
              aria-selected={filters.pick === pick}
              onClick={() => set("pick", pick)}
            >
              {t.filters.pick[pick]}
              {pick !== "all" && <span className="mono">{props.picks[pick].toLocaleString()}</span>}
            </button>
          ))}
        </div>
      )}

      {props.picks.best + props.picks.second + props.picks.spare > 0 && (
        <label className="top-pick" title={t.filters.topTitle}>
          {t.filters.topBefore}
          <input
            type="number"
            min={1}
            inputMode="numeric"
            className="mono"
            placeholder={t.filters.topAll}
            value={filters.top ?? ""}
            onChange={(event) => {
              const count = Math.floor(Number(event.target.value));
              set("top", event.target.value !== "" && count >= 1 ? count : null);
            }}
            onKeyDown={(event) => {
              // Enter or Escape hands the keys back to the photos.
              if (event.key === "Enter" || event.key === "Escape") event.currentTarget.blur();
            }}
          />
          {t.filters.topAfter}
        </label>
      )}

      {props.collections > 0 && (
        <button
          className={`flag-tab collections-toggle${filters.collection ? " is-on" : ""}`}
          aria-pressed={props.collectionsOpen}
          title={t.collections.title}
          onClick={() => props.onCollections(!props.collectionsOpen)}
        >
          {t.collections.button(props.collections)}
        </button>
      )}

      <div className="star-filter" title={t.filters.stars}>
        {[1, 2, 3, 4, 5].map((stars) => (
          <button
            key={stars}
            className={stars <= filters.minRating ? "is-on" : ""}
            onClick={() => set("minRating", filters.minRating === stars ? 0 : stars)}
            aria-label={`${t.filters.stars} ${stars}`}
          >
            ★
          </button>
        ))}
      </div>

      <div className="color-filter" title={t.filters.color}>
        {COLORS.map((color) => (
          <button
            key={color}
            className={`color-dot label-${color}${filters.color === color ? " is-on" : ""}`}
            onClick={() => set("color", filters.color === color ? null : color)}
            aria-label={t.marks.colors[color]}
          />
        ))}
      </div>

      {props.cameras.length > 1 && (
        <select value={filters.camera ?? ""} onChange={(event) => set("camera", event.target.value || null)}>
          <option value="">{t.filters.anyCamera}</option>
          {props.cameras.map((camera) => (
            <option key={camera}>{camera}</option>
          ))}
        </select>
      )}
      {props.lenses.length > 1 && (
        <select value={filters.lens ?? ""} onChange={(event) => set("lens", event.target.value || null)}>
          <option value="">{t.filters.anyLens}</option>
          {props.lenses.map((lens) => (
            <option key={lens}>{lens}</option>
          ))}
        </select>
      )}
      <select value={filters.shutter} onChange={(event) => set("shutter", event.target.value as ShutterFilter)}>
        {(Object.keys(t.filters.shutter) as ShutterFilter[]).map((key) => (
          <option key={key} value={key}>
            {t.filters.shutter[key]}
          </option>
        ))}
      </select>
      <select value={filters.iso} onChange={(event) => set("iso", event.target.value as IsoFilter)}>
        {(Object.keys(t.filters.iso) as IsoFilter[]).map((key) => (
          <option key={key} value={key}>
            {t.filters.iso[key]}
          </option>
        ))}
      </select>

      {props.quality.measured > 0 && (
        <>
          <select
            value={filters.quality}
            onChange={(event) => set("quality", event.target.value as QualityFilter)}
            title={t.quality.title}
          >
            {(Object.keys(t.filters.quality) as QualityFilter[]).map((key) => (
              <option key={key} value={key}>
                {t.filters.quality[key]}
                {key === "review" && t.filters.qualityCount(props.quality.review + props.quality.reject)}
                {key === "reject" && t.filters.qualityCount(props.quality.reject)}
              </option>
            ))}
          </select>
          <select value={filters.order} onChange={(event) => set("order", event.target.value as Order)}>
            {(Object.keys(t.filters.order) as Order[]).map((key) => (
              <option key={key} value={key}>
                {t.filters.order[key]}
              </option>
            ))}
          </select>
        </>
      )}

      {props.filtering && (
        <button className="text-button" onClick={props.onReset}>
          {t.filters.reset}
        </button>
      )}

      <div className="filterbar-end">
        {props.selected > 0 && (
          <button className="selection-chip" onClick={props.onClearSelection} title={t.clearSelection}>
            {t.selection(props.selected)} <span aria-hidden>×</span>
          </button>
        )}
        <span className="mono faint">{t.filters.showing(props.shown, counts.all)}</span>
        <label className="toggle">
          <input type="checkbox" checked={filters.stack} onChange={(event) => set("stack", event.target.checked)} />
          <span>{t.filters.stack}</span>
        </label>
        <label className="toggle">
          <input type="checkbox" checked={props.autoAdvance} onChange={(event) => props.onAutoAdvance(event.target.checked)} />
          <span>{t.filters.autoAdvance}</span>
        </label>
      </div>
    </div>
  );
}
