import React, { useEffect, useRef, useState } from 'react';
import { createPortal } from 'react-dom';

interface TooltipProps {
  title?: string;
  description: string;
  shortcut?: string;
  placement?: 'top' | 'bottom';
  wrapperClassName?: string;
  children: React.ReactElement;
}

export const Tooltip: React.FC<TooltipProps> = ({
  title,
  description,
  shortcut,
  placement = 'bottom',
  wrapperClassName = 'inline-flex',
  children,
}) => {
  const [visible, setVisible] = useState(false);
  const [coords, setCoords] = useState<{ top: number; left: number; actualPlacement: 'top' | 'bottom' }>({
    top: 0,
    left: 0,
    actualPlacement: placement,
  });
  const triggerRef = useRef<HTMLSpanElement>(null);
  const timerRef = useRef<ReturnType<typeof setTimeout> | null>(null);

  const computePosition = () => {
    const el = triggerRef.current;
    if (!el) return;
    const rect = el.getBoundingClientRect();
    const tooltipWidth = 264;
    const estHeight = title ? 76 : 54;
    const margin = 10;

    let actualPlacement = placement;
    if (placement === 'bottom' && rect.bottom + estHeight + 14 > window.innerHeight) {
      actualPlacement = 'top';
    } else if (placement === 'top' && rect.top - estHeight - 14 < 0) {
      actualPlacement = 'bottom';
    }

    const centerX = rect.left + rect.width / 2;
    const clampedLeft = Math.max(
      margin + tooltipWidth / 2,
      Math.min(window.innerWidth - margin - tooltipWidth / 2, centerX)
    );
    const top = actualPlacement === 'bottom' ? rect.bottom + 8 : rect.top - 8;

    setCoords({ top, left: clampedLeft, actualPlacement });
  };

  const handleEnter = () => {
    if (timerRef.current) clearTimeout(timerRef.current);
    timerRef.current = setTimeout(() => {
      computePosition();
      setVisible(true);
    }, 160);
  };

  const handleLeave = () => {
    if (timerRef.current) clearTimeout(timerRef.current);
    setVisible(false);
  };

  useEffect(() => {
    if (!visible) return;
    const dismiss = () => setVisible(false);
    window.addEventListener('mousedown', dismiss, true);
    window.addEventListener('click', dismiss, true);
    window.addEventListener('keydown', dismiss, true);
    window.addEventListener('scroll', dismiss, true);
    return () => {
      window.removeEventListener('mousedown', dismiss, true);
      window.removeEventListener('click', dismiss, true);
      window.removeEventListener('keydown', dismiss, true);
      window.removeEventListener('scroll', dismiss, true);
    };
  }, [visible]);

  useEffect(() => {
    return () => {
      if (timerRef.current) clearTimeout(timerRef.current);
    };
  }, []);

  return (
    <span
      ref={triggerRef}
      onMouseEnter={handleEnter}
      onMouseLeave={handleLeave}
      onMouseDown={handleLeave}
      onFocus={handleEnter}
      onBlur={handleLeave}
      className={wrapperClassName}
    >
      {children}
      {visible &&
        createPortal(
          <div
            role="tooltip"
            style={{
              position: 'fixed',
              top: coords.top,
              left: coords.left,
              transform:
                coords.actualPlacement === 'bottom'
                  ? 'translate(-50%, 0)'
                  : 'translate(-50%, -100%)',
              width: 264,
              zIndex: 9999,
            }}
            className="pointer-events-none rounded-xl border border-slate-700/90 bg-[#0b1220]/95 backdrop-blur-md px-3 py-2 shadow-2xl text-left"
          >
            {title && (
              <div className="flex items-center justify-between gap-2 mb-0.5">
                <span className="text-[11px] font-semibold text-white">{title}</span>
                {shortcut && (
                  <span className="px-1.5 py-0.5 rounded bg-slate-800 border border-slate-700 text-[10px] font-mono text-slate-300">
                    {shortcut}
                  </span>
                )}
              </div>
            )}
            <p className="text-[11px] leading-snug text-slate-300">{description}</p>
          </div>,
          document.body
        )}
    </span>
  );
};
