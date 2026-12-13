/**
 * The handful of UI primitives Agent Plugins draws with: native elements,
 * the styles in `App.css`, and just enough script for keyboard and focus
 * handling. Everything opens and closes at once; nothing blurs or animates
 * except the spinner, so a software-rendered Windows VM paints each change
 * a single time.
 */
import { createContext, useContext, useEffect, useId, useLayoutEffect, useRef, useState } from "react";
import type { ButtonHTMLAttributes, InputHTMLAttributes, JSX, KeyboardEvent, MouseEvent, ReactNode } from "react";
import { createPortal } from "react-dom";

export type Color = "blue" | "gray" | "amber" | "green" | "red" | "teal" | "orange";

type ClassPart = string | false | null | undefined;

function cx(...parts: readonly ClassPart[]): string {
  return parts.filter((part): part is string => typeof part === "string" && part.length > 0).join(" ");
}

/* Text */

type TextSize = "1" | "2" | "3";

export function Text({
  as: Tag = "span",
  color,
  size,
  weight,
  className,
  role,
  title,
  children
}: Readonly<{
  as?: "span" | "p" | "label" | "div";
  color?: Color;
  size?: TextSize;
  weight?: "medium" | "bold";
  className?: string;
  role?: string;
  title?: string;
  children?: ReactNode;
}>): JSX.Element {
  return (
    <Tag
      className={cx("text", size !== undefined && `size-${size}`, color !== undefined && `c-${color} text-colored`, weight !== undefined && `weight-${weight}`, className)}
      role={role}
      title={title}
    >
      {children}
    </Tag>
  );
}

export function Heading({ as: Tag, size, children }: Readonly<{ as: "h1" | "h2" | "h3"; size: "3" | "4" | "5" | "7"; children: ReactNode }>): JSX.Element {
  return <Tag className={`heading heading-${size}`}>{children}</Tag>;
}

export function Code({ size, variant = "soft", className, children }: Readonly<{ size?: "1"; variant?: "soft" | "ghost"; className?: string; children: ReactNode }>): JSX.Element {
  return <code className={cx("code", `code-${variant}`, size !== undefined && `size-${size}`, className)}>{children}</code>;
}

export function Link({ href, size, onClick, children }: Readonly<{ href: string; size?: TextSize; onClick: (event: MouseEvent<HTMLAnchorElement>) => void; children: ReactNode }>): JSX.Element {
  return (
    <a className={cx("link", size !== undefined && `size-${size}`)} href={href} onClick={onClick}>
      {children}
    </a>
  );
}

export function VisuallyHidden({ children }: Readonly<{ children: ReactNode }>): JSX.Element {
  return <span className="visually-hidden">{children}</span>;
}

/* Badge */

export type BadgeVariant = "soft" | "solid" | "outline";

/** The classes that make an element look like a badge, for a badge that is also a button. */
export function badgeClassName(color: Color, variant: BadgeVariant = "soft"): string {
  return `badge badge-${variant} c-${color}`;
}

export function Badge({ color, variant, className, title, children }: Readonly<{ color: Color; variant?: BadgeVariant; className?: string; title?: string; children: ReactNode }>): JSX.Element {
  return (
    <span className={cx(badgeClassName(color, variant), className)} title={title}>
      {children}
    </span>
  );
}

/* Spinner */

export function Spinner({ size = "2" }: Readonly<{ size?: "1" | "2" | "3" }>): JSX.Element {
  return <span className={`spinner spinner-${size}`} aria-hidden="true" />;
}

/* Button */

export type ButtonVariant = "solid" | "soft" | "ghost";

type ButtonProps = Readonly<
  Omit<ButtonHTMLAttributes<HTMLButtonElement>, "color" | "type"> & {
    variant?: ButtonVariant;
    /** Without one, the button takes its container's color, as inside a notice, and blue elsewhere. */
    color?: Color;
    size?: "1" | "2";
    /** Shows a spinner in place of the label, keeping the button's width, and disables it. */
    loading?: boolean;
  }
>;

function buttonClassName(variant: ButtonVariant, color: Color | undefined, size: "1" | "2", className?: string): string {
  return cx("button", `button-${variant}`, `button-${size}`, color !== undefined && `c-${color}`, className);
}

export function Button({ variant = "solid", color, size = "2", loading = false, disabled = false, className, children, ...rest }: ButtonProps): JSX.Element {
  return (
    <button {...rest} type="button" className={buttonClassName(variant, color, size, cx(loading && "button-loading", className))} disabled={disabled || loading} aria-busy={loading ? true : undefined}>
      {loading ? (
        <>
          <span className="button-label">{children}</span>
          <span className="button-spinner">
            <Spinner size={size === "1" ? "1" : "2"} />
          </span>
        </>
      ) : (
        children
      )}
    </button>
  );
}

/* Callout */

export function Callout({ color, role, className, children }: Readonly<{ color: Color; role?: "alert" | "status"; className?: string; children: ReactNode }>): JSX.Element {
  return (
    <div className={cx("callout", `c-${color}`, className)} role={role}>
      {children}
    </div>
  );
}

export function CalloutText({ children }: Readonly<{ children: ReactNode }>): JSX.Element {
  return <p className="callout-text">{children}</p>;
}

/* Card */

export function Card({ className, id, children }: Readonly<{ className?: string; id?: string | undefined; children: ReactNode }>): JSX.Element {
  return (
    <div className={cx("card", className)} id={id}>
      {children}
    </div>
  );
}

/* Form controls */

export function TextField({ className, ...rest }: Readonly<Omit<InputHTMLAttributes<HTMLInputElement>, "size">>): JSX.Element {
  return <input {...rest} className={cx("text-field", className)} />;
}

export function Checkbox({ checked, onCheckedChange }: Readonly<{ checked: boolean; onCheckedChange: (checked: boolean) => void }>): JSX.Element {
  return (
    <input
      type="checkbox"
      className="checkbox"
      checked={checked}
      onChange={(event) => {
        onCheckedChange(event.currentTarget.checked);
      }}
    />
  );
}

export type SelectOption<T extends string> = Readonly<{ value: T; label: string }>;

/** A native `<select>`: the platform draws and positions its list, and keyboard use comes for free. */
export function Select<T extends string>({
  value,
  options,
  onValueChange,
  label
}: Readonly<{ value: T; options: readonly SelectOption<T>[]; onValueChange: (value: T) => void; label: string }>): JSX.Element {
  return (
    <select
      className="select"
      aria-label={label}
      value={value}
      onChange={(event) => {
        const chosen = options.find((option) => option.value === event.currentTarget.value);
        if (chosen !== undefined) {
          onValueChange(chosen.value);
        }
      }}
    >
      {options.map((option) => (
        <option key={option.value} value={option.value}>
          {option.label}
        </option>
      ))}
    </select>
  );
}

/* Tabs */

type TabsState = Readonly<{ value: string; onValueChange: (value: string) => void; baseId: string }>;

const TabsContext = createContext<TabsState | null>(null);

function useTabs(): TabsState {
  const tabs = useContext(TabsContext);
  if (tabs === null) {
    throw new Error("Tabs parts must sit inside TabsRoot.");
  }
  return tabs;
}

function tabId(baseId: string, value: string): string {
  return `${baseId}-tab-${value}`;
}

function panelId(baseId: string, value: string): string {
  return `${baseId}-panel-${value}`;
}

export function TabsRoot({ value, onValueChange, children }: Readonly<{ value: string; onValueChange: (value: string) => void; children: ReactNode }>): JSX.Element {
  const baseId = useId();
  return (
    <TabsContext.Provider value={{ value, onValueChange, baseId }}>
      <div className="tabs">{children}</div>
    </TabsContext.Provider>
  );
}

const TAB_KEYS: Readonly<Record<string, (index: number, count: number) => number>> = {
  ArrowRight: (index, count) => (index + 1) % count,
  ArrowLeft: (index, count) => (index - 1 + count) % count,
  Home: () => 0,
  End: (_index, count) => count - 1
};

/** Arrow keys, Home, and End move between tabs and select the one they land on, as the ARIA tabs pattern describes. */
function onTabListKeyDown(event: KeyboardEvent<HTMLDivElement>): void {
  const move = TAB_KEYS[event.key];
  if (move === undefined) {
    return;
  }
  const tabs = [...event.currentTarget.querySelectorAll<HTMLButtonElement>('[role="tab"]')];
  const current = tabs.findIndex((tab) => tab === document.activeElement);
  const next = tabs[move(Math.max(current, 0), tabs.length)];
  if (next !== undefined) {
    event.preventDefault();
    next.focus();
    next.click();
  }
}

export function TabsList({ className, label, children }: Readonly<{ className?: string; label: string; children: ReactNode }>): JSX.Element {
  return (
    <div className={cx("tabs-list", className)} role="tablist" aria-label={label} onKeyDown={onTabListKeyDown}>
      {children}
    </div>
  );
}

export function TabsTrigger({ value, children }: Readonly<{ value: string; children: ReactNode }>): JSX.Element {
  const tabs = useTabs();
  const selected = tabs.value === value;
  return (
    <button
      type="button"
      role="tab"
      className="tab"
      id={tabId(tabs.baseId, value)}
      aria-selected={selected}
      aria-controls={panelId(tabs.baseId, value)}
      tabIndex={selected ? 0 : -1}
      onClick={() => {
        if (!selected) {
          tabs.onValueChange(value);
        }
      }}
    >
      <span className="tab-inner">{children}</span>
      <span className="tab-inner tab-inner-sizer" aria-hidden="true">
        {children}
      </span>
    </button>
  );
}

export function TabsContent({ value, children }: Readonly<{ value: string; children: ReactNode }>): JSX.Element | null {
  const tabs = useTabs();
  if (tabs.value !== value) {
    return null;
  }
  return (
    <div className="tabs-content" role="tabpanel" id={panelId(tabs.baseId, value)} aria-labelledby={tabId(tabs.baseId, value)} tabIndex={0}>
      {children}
    </div>
  );
}

/* Dialog */

/**
 * A modal `<dialog>`, open for as long as it is mounted: render it only while
 * it should show. Escape and a click on the backdrop call `onClose`, and focus
 * goes back to whatever had it when the dialog opened.
 */
export function Dialog({
  title,
  description,
  maxWidth,
  onClose,
  children
}: Readonly<{ title: ReactNode; description: ReactNode; maxWidth: number; onClose: () => void; children: ReactNode }>): JSX.Element {
  const ref = useRef<HTMLDialogElement>(null);
  const titleId = useId();
  const descriptionId = useId();
  useEffect(() => {
    const dialog = ref.current;
    if (dialog === null) {
      return undefined;
    }
    const opener = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    dialog.showModal();
    return () => {
      dialog.close();
      if (opener?.isConnected === true) {
        opener.focus();
      }
    };
  }, []);
  return (
    <dialog
      ref={ref}
      className="dialog"
      style={{ maxWidth: `min(${String(maxWidth)}px, calc(100vw - 32px))` }}
      aria-labelledby={titleId}
      aria-describedby={descriptionId}
      onCancel={(event) => {
        // The window decides when the dialog goes away; Escape only asks.
        event.preventDefault();
        onClose();
      }}
      onClose={() => {
        // The platform can still close it on its own (a second Escape); keep the window in step.
        if (ref.current?.open === false) {
          onClose();
        }
      }}
      onMouseDown={(event) => {
        // The content fills the dialog box, so only the backdrop targets the dialog itself.
        if (event.target === event.currentTarget) {
          onClose();
        }
      }}
    >
      <div className="dialog-body">
        <h2 className="heading heading-5 dialog-title" id={titleId}>
          {title}
        </h2>
        <p className="text size-2 dialog-description" id={descriptionId}>
          {description}
        </p>
        {children}
      </div>
    </dialog>
  );
}

/* Dropdown menu */

type MenuState = Readonly<{ close: () => void }>;

const MenuContext = createContext<MenuState | null>(null);

const VIEWPORT_MARGIN = 10;
const MENU_OFFSET = 4;

/** Below the trigger, start-aligned, flipped above it or slid sideways when it would leave the window. */
function menuPosition(trigger: HTMLElement, menu: HTMLElement): Readonly<{ top: number; left: number }> {
  const anchor = trigger.getBoundingClientRect();
  const { width, height } = menu.getBoundingClientRect();
  const below = anchor.bottom + MENU_OFFSET;
  const above = anchor.top - MENU_OFFSET - height;
  const fitsBelow = below + height <= window.innerHeight - VIEWPORT_MARGIN;
  const top = fitsBelow || above < VIEWPORT_MARGIN ? below : above;
  const maxTop = Math.max(VIEWPORT_MARGIN, window.innerHeight - VIEWPORT_MARGIN - height);
  const maxLeft = Math.max(VIEWPORT_MARGIN, window.innerWidth - VIEWPORT_MARGIN - width);
  return { top: Math.min(Math.max(top, VIEWPORT_MARGIN), maxTop), left: Math.min(Math.max(anchor.left, VIEWPORT_MARGIN), maxLeft) };
}

function menuItems(menu: HTMLElement | null): readonly HTMLElement[] {
  return menu === null ? [] : [...menu.querySelectorAll<HTMLElement>('[role="menuitem"]')];
}

const ITEM_KEYS: Readonly<Record<string, (index: number, count: number) => number>> = {
  ArrowDown: (index, count) => (index + 1) % count,
  ArrowUp: (index, count) => (index - 1 + count) % count,
  Home: () => 0,
  End: (_index, count) => count - 1
};

type Opening = "first" | "last" | "menu";

/**
 * A button that opens a short list of actions. The list is portalled to
 * `<body>`, so a card's overflow or paint containment never clips it, and
 * placed to stay inside the window. Escape, Tab, a click elsewhere, and a
 * scroll close it.
 */
export function DropdownMenu({ label, ariaLabel, disabled, children }: Readonly<{ label: string; ariaLabel: string; disabled: boolean; children: ReactNode }>): JSX.Element {
  const [opening, setOpening] = useState<Opening | null>(null);
  const triggerRef = useRef<HTMLButtonElement>(null);
  const menuRef = useRef<HTMLDivElement>(null);
  const menuId = useId();
  const open = opening !== null;

  const close = (refocus: boolean): void => {
    setOpening(null);
    if (refocus) {
      triggerRef.current?.focus();
    }
  };

  useLayoutEffect(() => {
    const trigger = triggerRef.current;
    const menu = menuRef.current;
    if (opening === null || trigger === null || menu === null) {
      return;
    }
    const { top, left } = menuPosition(trigger, menu);
    menu.style.top = `${String(top)}px`;
    menu.style.left = `${String(left)}px`;
    const items = menuItems(menu);
    const target = opening === "first" ? items.at(0) : opening === "last" ? items.at(-1) : menu;
    target?.focus();
  }, [opening]);

  useEffect(() => {
    if (!open) {
      return undefined;
    }
    const onPointerDown = (event: PointerEvent): void => {
      const target = event.target;
      if (target instanceof Node && (menuRef.current?.contains(target) === true || triggerRef.current?.contains(target) === true)) {
        return;
      }
      setOpening(null);
    };
    const onViewportChange = (): void => {
      setOpening(null);
    };
    // The page moving would leave the list behind; the list scrolling itself is fine.
    const onScroll = (event: Event): void => {
      if (!(event.target instanceof Node && menuRef.current?.contains(event.target) === true)) {
        setOpening(null);
      }
    };
    document.addEventListener("pointerdown", onPointerDown, true);
    window.addEventListener("scroll", onScroll, true);
    window.addEventListener("resize", onViewportChange);
    window.addEventListener("blur", onViewportChange);
    return () => {
      document.removeEventListener("pointerdown", onPointerDown, true);
      window.removeEventListener("scroll", onScroll, true);
      window.removeEventListener("resize", onViewportChange);
      window.removeEventListener("blur", onViewportChange);
    };
  }, [open]);

  const onMenuKeyDown = (event: KeyboardEvent<HTMLDivElement>): void => {
    if (event.key === "Escape" || event.key === "Tab") {
      event.preventDefault();
      close(true);
      return;
    }
    const move = ITEM_KEYS[event.key];
    const items = menuItems(menuRef.current);
    if (move === undefined || items.length === 0) {
      return;
    }
    event.preventDefault();
    const current = items.findIndex((item) => item === document.activeElement);
    items[current === -1 ? (event.key === "ArrowUp" ? items.length - 1 : 0) : move(current, items.length)]?.focus();
  };

  return (
    <>
      <button
        ref={triggerRef}
        type="button"
        className={buttonClassName("soft", "gray", "2", "menu-trigger")}
        aria-label={ariaLabel}
        aria-haspopup="menu"
        aria-expanded={open}
        aria-controls={open ? menuId : undefined}
        disabled={disabled}
        onClick={(event) => {
          // A click opens with the list itself focused; Enter and Space arrive as a click with no pointer.
          setOpening(open ? null : event.detail === 0 ? "first" : "menu");
        }}
        onKeyDown={(event) => {
          if (event.key === "ArrowDown" || event.key === "ArrowUp") {
            event.preventDefault();
            setOpening(event.key === "ArrowDown" ? "first" : "last");
          }
        }}
      >
        {label}
        <svg className="menu-trigger-icon" width="9" height="9" viewBox="0 0 9 9" aria-hidden="true">
          <path d="M0.135 2.198a.5.5 0 0 1 .667-.063l3.698 3.03 3.698-3.03a.5.5 0 1 1 .634.773L4.5 6.243.468 2.908a.5.5 0 0 1-.333-.71Z" fill="currentColor" />
        </svg>
      </button>
      {open
        ? createPortal(
            <MenuContext.Provider
              value={{
                close: () => {
                  close(true);
                }
              }}
            >
              <div ref={menuRef} id={menuId} className="menu" role="menu" aria-label={ariaLabel} tabIndex={-1} onKeyDown={onMenuKeyDown}>
                {children}
              </div>
            </MenuContext.Provider>,
            document.body
          )
        : null}
    </>
  );
}

export function DropdownMenuItem({ onSelect, children }: Readonly<{ onSelect: () => void; children: ReactNode }>): JSX.Element {
  const menu = useContext(MenuContext);
  return (
    <button
      type="button"
      role="menuitem"
      className="menu-item"
      tabIndex={-1}
      onPointerMove={(event) => {
        // Hover and keyboard share one highlight, the focused item, as in a native menu.
        if (document.activeElement !== event.currentTarget) {
          event.currentTarget.focus();
        }
      }}
      onClick={() => {
        // Close first so focus is back on the trigger before the action opens anything of its own.
        menu?.close();
        onSelect();
      }}
    >
      {children}
    </button>
  );
}
