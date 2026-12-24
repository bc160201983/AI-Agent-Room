import { RefObject, useLayoutEffect, useRef } from 'react';

// While a window such as Settings is open, the keyboard stays in it. The room behind it can't be typed in, clicked
// or reached with Tab, so Escape closes the window instead of stopping the agents. Closing it gives focus back.
export function useOpenWindow(shell: RefObject<HTMLElement>, open: string | null) {
  const before = useRef<Element | null>(null);
  const was = useRef(open);
  // Read while drawing, because a window that focuses its own box takes the focus as soon as it is on the page.
  if (open && !was.current) before.current = document.activeElement;
  was.current = open;
  const behind = () => shell.current?.querySelectorAll(':scope > :is(.rail, .stage, .inspector)') ?? [];
  // Runs on every draw, because a panel can be replaced while a window is open.
  useLayoutEffect(() => { for (const part of behind()) part.toggleAttribute('inert', !!open); });
  useLayoutEffect(() => {
    if (!open) return;
    const dialog = shell.current?.querySelector<HTMLElement>(':scope > :is(.overlay, .settings-overlay) [role=dialog]');
    if (dialog && !dialog.contains(document.activeElement)) dialog.focus({ preventScroll: true });
    return () => {
      for (const part of behind()) part.removeAttribute('inert');
      if (before.current instanceof HTMLElement && before.current.isConnected) before.current.focus({ preventScroll: true });
    };
  }, [open]);
}
