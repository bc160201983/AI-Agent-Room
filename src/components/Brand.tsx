import { ProviderId } from '../../shared/types';
import { Waypoints, Box } from 'lucide-react';

export function Logo({ size = 25 }: { size?: number }) {
  return <svg width={size} height={size} viewBox="0 0 26 26" fill="none" aria-hidden>
    <rect x="1" y="1" width="24" height="24" rx="7" fill="#f4f4f5"/>
    <path d="M7.5 18 13 7.5 18.5 18M9.7 14.3h6.6" stroke="#111113" strokeWidth="2.2" strokeLinecap="round" strokeLinejoin="round"/>
  </svg>;
}

// Shown wherever an agent is working.
export function Ring({ size = 13 }: { size?: number }) {
  return <i className="work-ring animate-spin" style={{ width: size, height: size }} aria-hidden/>;
}

export function AgentMark({ id, size = 19 }: { id: ProviderId; size?: number }) {
  if (id === 'ollama') return <Box size={size} color="#8f8f98"/>;
  if (id === 'openrouter') return <Waypoints size={size} color="#8f8f98"/>;
  return <svg width={size} height={size} viewBox="0 0 36 36" fill="none" aria-hidden>
    {id === 'claude' && Array.from({ length: 13 }, (_,i) => <path key={i}
      d={i % 2 ? 'M16.1 18 16 2 19 1.5 19.8 18Z' : 'M16.1 18 16.6 3 20 3.4 19.8 18Z'}
      fill="#f08a64" transform={'rotate(' + (i * 360 / 13) + ' 18 18)'}/>)}
    {id === 'chatgpt' && <g stroke="#4fd6a1" strokeWidth="2.05" strokeLinejoin="round">
      {Array.from({ length: 6 }, (_,i) => <path key={i} transform={'rotate(' + (i*60) + ' 18 18)'}
        d="M13.2 20.77V10.6l8.4-4.85a7.2 7.2 0 0 1 10.25 8.85"/>)}
    </g>}
    {id === 'gemini' && <path d="M18 0Q20 15.6 36 18 20.5 20.2 18 36 15.8 20.5 0 18 15.5 15.6 18 0" fill="#7da7ff"/>}
  </svg>;
}

export function TeamArtwork() {
  return <div className="team-art" aria-hidden>
    {(['claude','chatgpt','gemini'] as const).map(id => <AgentMark key={id} id={id} size={26}/>)}
  </div>;
}
