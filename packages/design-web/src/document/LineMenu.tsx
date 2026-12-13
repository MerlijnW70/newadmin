import { t, type Locale, type MessageKey } from "@app/i18n";
import { useEffect, useRef, useState, type KeyboardEvent } from "react";
import styles from "./LineMenu.module.css";

export type MenuCommand = "tiers" | "date" | "optional" | "discount" | "move_up" | "move_down" | "duplicate" | "delete";

export interface MenuItem {
  command: MenuCommand;
  checked?: boolean;
  disabled?: boolean;
}

export interface LineMenuProps {
  options: readonly MenuItem[];
  manage: readonly MenuItem[];
  onCommand(command: MenuCommand): void;
  locale: Locale;
}

const ITEM = '[role^="menuitem"]:not([aria-disabled="true"])';

export function CheckIcon() {
  return (
    <svg className={styles.icon} viewBox="0 0 20 20" fill="currentColor" aria-hidden="true">
      <path d="M7.6 13.2 4.4 10l-1.2 1.2 4.4 4.4 9.2-9.2-1.2-1.2z" />
    </svg>
  );
}

function MoreIcon() {
  return (
    <svg className={styles.icon} viewBox="0 0 20 20" fill="currentColor" aria-hidden="true">
      <path d="M10 6a1.5 1.5 0 110-3 1.5 1.5 0 010 3zm0 5.5a1.5 1.5 0 110-3 1.5 1.5 0 010 3zm0 5.5a1.5 1.5 0 110-3 1.5 1.5 0 010 3z" />
    </svg>
  );
}

export function LineMenu({ options, manage, onCommand, locale }: LineMenuProps) {
  const [open, setOpen] = useState(false);
  const trigger = useRef<HTMLButtonElement>(null);
  const menu = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (open) menu.current?.querySelector<HTMLElement>(ITEM)?.focus();
  }, [open]);

  function close() {
    setOpen(false);
    trigger.current?.focus();
  }

  function onKeyDown(event: KeyboardEvent<HTMLDivElement>) {
    const items = [...(menu.current?.querySelectorAll<HTMLElement>(ITEM) ?? [])];
    const index = items.findIndex((item) => item === document.activeElement);
    const target =
      event.key === "ArrowDown" ? items[(index + 1) % items.length]
      : event.key === "ArrowUp" ? items[(index - 1 + items.length) % items.length]
      : event.key === "Home" ? items[0]
      : event.key === "End" ? items[items.length - 1]
      : undefined;
    if (event.key === "Escape" || event.key === "Tab") {
      event.preventDefault();
      close();
    } else if (target !== undefined) {
      event.preventDefault();
      target.focus();
    }
  }

  function item({ command, checked, disabled = false }: MenuItem) {
    const key: MessageKey = `lines.menu.${command}`;
    return (
      <button
        key={command}
        type="button"
        role={checked === undefined ? "menuitem" : "menuitemcheckbox"}
        aria-checked={checked}
        aria-disabled={disabled ? true : undefined}
        tabIndex={-1}
        data-command={command}
        className={command === "delete" ? `${styles.item} ${styles.danger}` : styles.item}
        onClick={() => {
          if (disabled) return;
          close();
          onCommand(command);
        }}
      >
        <span>{t(locale, key)}</span>
        {checked === true ? <CheckIcon /> : null}
      </button>
    );
  }

  return (
    <div
      className={styles.anchor}
      onBlur={(event) => {
        if (!(event.relatedTarget instanceof Node && event.currentTarget.contains(event.relatedTarget))) setOpen(false);
      }}
    >
      <button
        ref={trigger}
        type="button"
        className={styles.trigger}
        aria-label={t(locale, "lines.menu.open")}
        aria-haspopup="menu"
        aria-expanded={open}
        aria-controls={open ? "line-menu" : undefined}
        onClick={() => setOpen((current) => !current)}
      >
        <MoreIcon />
      </button>
      {open ? (
        <div id="line-menu" ref={menu} role="menu" aria-label={t(locale, "lines.menu.open")} className={styles.menu} onKeyDown={onKeyDown}>
          <div role="group" aria-label={t(locale, "lines.menu.section_options")}>
            <p className={styles.section} aria-hidden="true">
              {t(locale, "lines.menu.section_options")}
            </p>
            {options.map(item)}
          </div>
          <div role="separator" className={styles.separator} />
          <div role="group" aria-label={t(locale, "lines.menu.section_manage")}>
            <p className={styles.section} aria-hidden="true">
              {t(locale, "lines.menu.section_manage")}
            </p>
            {manage.map(item)}
          </div>
        </div>
      ) : null}
    </div>
  );
}
