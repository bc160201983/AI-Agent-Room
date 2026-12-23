import { KeyboardEvent, RefObject, useEffect, useRef, useState } from 'react';
import { ChevronDown, ChevronUp, Search, X } from 'lucide-react';

const ALL = 'chat-find';
const CURRENT = 'chat-find-current';
const supported = () => typeof Highlight !== 'undefined' && typeof CSS !== 'undefined' && 'highlights' in CSS;

function clear() {
  if (!supported()) return;
  CSS.highlights.delete(ALL);
  CSS.highlights.delete(CURRENT);
}

// Finds text in the conversation and highlights it without changing the page.
export function FindBar({ scope, version, focusKey, onClose }: { scope: RefObject<HTMLElement>; version: string; focusKey: number; onClose: () => void }) {
  const input = useRef<HTMLInputElement>(null);
  const [query, setQuery] = useState('');
  const [found, setFound] = useState<Range[]>([]);
  const [index, setIndex] = useState(0);
  useEffect(() => {
    input.current?.focus();
    input.current?.select();
  }, [focusKey]);
  useEffect(() => clear, []);
  useEffect(() => {
    const timer = window.setTimeout(() => {
      const root = scope.current;
      const wanted = query.trim().toLowerCase();
      const ranges: Range[] = [];
      if (root && wanted) {
        const walker = document.createTreeWalker(root, NodeFilter.SHOW_TEXT, {
          acceptNode: node => (node.parentElement?.closest('button, textarea, input, svg, [hidden]') ? NodeFilter.FILTER_REJECT : NodeFilter.FILTER_ACCEPT),
        });
        for (let node = walker.nextNode(); node && ranges.length < 1000; node = walker.nextNode()) {
          const text = node.textContent!.toLowerCase();
          for (let at = text.indexOf(wanted); at >= 0 && ranges.length < 1000; at = text.indexOf(wanted, at + wanted.length)) {
            const range = document.createRange();
            range.setStart(node, at);
            range.setEnd(node, at + wanted.length);
            ranges.push(range);
          }
        }
      }
      setFound(ranges);
      setIndex(previous => Math.min(previous, Math.max(0, ranges.length - 1)));
    }, 90);
    return () => window.clearTimeout(timer);
  }, [query, version, scope]);
  useEffect(() => {
    if (!supported()) return;
    if (!found.length) return clear();
    CSS.highlights.set(ALL, new Highlight(...found));
    const current = found[index];
    if (!current) return;
    CSS.highlights.set(CURRENT, new Highlight(current));
    const box = current.getBoundingClientRect();
    const view = scope.current?.getBoundingClientRect();
    if (view && (box.top < view.top + 40 || box.bottom > view.bottom - 40)) {
      current.startContainer.parentElement?.scrollIntoView({ block: 'center' });
    }
  }, [found, index, scope]);
  function move(step: number) {
    if (found.length) setIndex((index + step + found.length) % found.length);
  }
  function onKeyDown(event: KeyboardEvent) {
    if (event.key === 'Escape') { event.preventDefault(); event.stopPropagation(); onClose(); }
    if (event.key === 'Enter') { event.preventDefault(); move(event.shiftKey ? -1 : 1); }
  }
  return <div className="find-bar" role="search" aria-label="Find in chat">
    <Search size={15}/>
    <input ref={input} value={query} onChange={e => setQuery(e.target.value)} onKeyDown={onKeyDown} placeholder="Find in chat" aria-label="Find in chat"/>
    <small aria-live="polite">{query.trim() ? (found.length ? (index + 1) + ' of ' + found.length + (found.length >= 1000 ? '+' : '') : 'No matches') : ''}</small>
    <button disabled={found.length < 2} onClick={() => move(-1)} title="Previous · Shift Enter" aria-label="Previous match"><ChevronUp size={16}/></button>
    <button disabled={found.length < 2} onClick={() => move(1)} title="Next · Enter" aria-label="Next match"><ChevronDown size={16}/></button>
    <button onClick={onClose} title="Close · Esc" aria-label="Close find"><X size={15}/></button>
  </div>;
}
