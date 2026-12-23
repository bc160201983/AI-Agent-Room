import { CSSProperties, KeyboardEvent, ReactNode, useEffect, useRef, useState } from 'react';
import { Check } from 'lucide-react';

interface MenuProps {
  id: string;
  label: string;
  title?: string;
  className?: string;
  align?: 'left' | 'right';
  disabled?: boolean;
  trigger: ReactNode;
  children: ReactNode;
}

const enabledItems = (menu: HTMLElement) => [...menu.querySelectorAll<HTMLElement>('[role^=menuitem]:not(:disabled)')];

export function openMenu(id: string) {
  const menu = document.getElementById(id);
  if (menu && !menu.matches(':popover-open')) menu.showPopover();
}

// Uses the browser's popover layer, so menus close on an outside click or Escape and are never clipped.
export function Menu({ id, label, title, className = '', align = 'left', disabled, trigger, children }: MenuProps) {
  const menu = useRef<HTMLDivElement>(null);
  const [open, setOpen] = useState(false);
  const anchor = '--' + id;

  useEffect(() => {
    const element = menu.current!;
    const changed = (event: Event) => setOpen((event as ToggleEvent).newState === 'open');
    element.addEventListener('beforetoggle', changed);
    return () => element.removeEventListener('beforetoggle', changed);
  }, []);
  useEffect(() => {
    if (!open) return;
    const items = enabledItems(menu.current!);
    (items.find(item => item.ariaChecked === 'true') ?? items[0])?.focus();
  }, [open]);
  useEffect(() => {
    if (disabled && menu.current!.matches(':popover-open')) menu.current!.hidePopover();
  }, [disabled]);

  function navigate(event: KeyboardEvent) {
    const items = enabledItems(menu.current!);
    const at = items.indexOf(document.activeElement as HTMLElement);
    const to = { ArrowDown: at + 1, ArrowRight: at + 1, ArrowUp: at < 0 ? -1 : at - 1, ArrowLeft: at < 0 ? -1 : at - 1, Home: 0, End: -1 }[event.key];
    if (event.key === 'Tab') return menu.current!.hidePopover();
    if (to === undefined || !items.length) return;
    event.preventDefault();
    items.at(to % items.length)!.focus();
  }

  return <>
    <button type="button" className={className} disabled={disabled} title={title} aria-label={label} aria-haspopup="menu"
      aria-expanded={open} style={{ anchorName: anchor } as CSSProperties} {...{ popovertarget: id }}>{trigger}</button>
    <div id={id} ref={menu} role="menu" aria-label={label} className={'menu ' + align} onKeyDown={navigate}
      style={{ positionAnchor: anchor } as CSSProperties} {...{ popover: 'auto' }}>{open && children}</div>
  </>;
}

interface ItemProps {
  icon?: ReactNode;
  label: string;
  detail?: string;
  aside?: string;
  // Set for items that show a current choice.
  checked?: boolean;
  toggle?: boolean;
  disabled?: boolean;
  title?: string;
  onSelect: () => void;
}

export function MenuItem({ icon, label, detail, aside, checked, toggle, disabled, title, onSelect }: ItemProps) {
  return <button type="button" className="menu-item" disabled={disabled} title={title} aria-checked={checked} tabIndex={-1}
    role={checked === undefined ? 'menuitem' : toggle ? 'menuitemcheckbox' : 'menuitemradio'}
    onClick={event => {
      event.currentTarget.closest<HTMLElement>('[popover]')?.hidePopover();
      onSelect();
    }}>
    {icon}
    <span><b>{label}</b>{detail && <small>{detail}</small>}</span>
    {aside && <em>{aside}</em>}
    {checked && <Check className="chosen" size={15} aria-hidden="true"/>}
  </button>;
}
