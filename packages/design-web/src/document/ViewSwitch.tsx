import { t, type Locale } from "@app/i18n";
import type { LinesMode } from "@app/logic";
import { useRef, type KeyboardEvent } from "react";
import styles from "./LinesEditor.module.css";

export interface ViewSwitchProps {
  modes: readonly LinesMode[];
  mode: LinesMode;
  onChange(mode: LinesMode): void;
  locale: Locale;
}

const STEP: Readonly<Record<string, number>> = { ArrowRight: 1, ArrowDown: 1, ArrowLeft: -1, ArrowUp: -1 };

export function ViewSwitch({ modes, mode, onChange, locale }: ViewSwitchProps) {
  const list = useRef<HTMLDivElement>(null);
  function onKeyDown(event: KeyboardEvent<HTMLDivElement>) {
    const step = STEP[event.key];
    const edge = event.key === "Home" ? 0 : event.key === "End" ? modes.length - 1 : undefined;
    if (step === undefined && edge === undefined) return;
    event.preventDefault();
    const index = edge ?? (modes.indexOf(mode) + (step ?? 0) + modes.length) % modes.length;
    const next = modes[index] ?? mode;
    onChange(next);
    list.current?.querySelector<HTMLElement>(`[data-mode="${next}"]`)?.focus();
  }
  return (
    <div ref={list} className={styles.switch} role="tablist" aria-label={t(locale, "lines.view.label")} onKeyDown={onKeyDown}>
      {modes.map((entry) => (
        <button
          key={entry}
          type="button"
          role="tab"
          data-mode={entry}
          className={styles.tab}
          aria-selected={entry === mode}
          tabIndex={entry === mode ? 0 : -1}
          onClick={() => onChange(entry)}
        >
          {t(locale, `lines.view.${entry}`)}
        </button>
      ))}
    </div>
  );
}
