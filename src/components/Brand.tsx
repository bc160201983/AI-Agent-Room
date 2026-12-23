import { ProviderId } from '../../shared/types';
import { Waypoints, Box } from 'lucide-react';

export function Logo() {
  return <svg width="32" height="32" viewBox="0 0 32 32" fill="none" aria-hidden>
    <path d="M2 20.8 16 28l14-7.2V24L16 31 2 24Z" fill="#328872"/>
    <path d="M2 14.7 16 22l14-7.3v3.5l-14 7.1-14-7.1Z" fill="#56ceb1"/>
    <path d="M2 9.2 16 2l14 7.2v2.9l-14 7-14-7Z" fill="#86f3d7"/>
    <path d="m9.6 10 6.4-3.3 6.4 3.3-6.4 3.3Z" fill="#122923"/>
  </svg>;
}

export function AgentMark({ id, size = 19 }: { id: ProviderId; size?: number }) {
  if (id === 'ollama') return <Box size={size} color="#c8b0ff"/>;
  if (id === 'openrouter') return <Waypoints size={size} color="#ff96bb"/>;
  return <svg width={size} height={size} viewBox="0 0 36 36" fill="none" aria-hidden>
    {id === 'claude' && Array.from({ length: 13 }, (_,i) => <path key={i}
      d={i % 2 ? 'M16.1 18 16 2 19 1.5 19.8 18Z' : 'M16.1 18 16.6 3 20 3.4 19.8 18Z'}
      fill="#fa9069" transform={'rotate(' + (i * 360 / 13) + ' 18 18)'}/>)}
    {id === 'chatgpt' && <g stroke="#72ebc7" strokeWidth="2.05" strokeLinejoin="round">
      {Array.from({ length: 6 }, (_,i) => <path key={i} transform={'rotate(' + (i*60) + ' 18 18)'}
        d="M13.2 20.77V10.6l8.4-4.85a7.2 7.2 0 0 1 10.25 8.85"/>)}
    </g>}
    {id === 'gemini' && <>
      <defs><linearGradient id="gem-mark" x1="0" y1="1" x2=".9" y2="0">
        <stop stopColor="#a287ff"/><stop offset=".5" stopColor="#699dfa"/><stop offset="1" stopColor="#8eddff"/>
      </linearGradient></defs>
      <path d="M18 0Q20 15.6 36 18 20.5 20.2 18 36 15.8 20.5 0 18 15.5 15.6 18 0" fill="url(#gem-mark)"/>
    </>}
  </svg>;
}

export function TeamArtwork() {
  return <div className="team-art" aria-hidden>
    <svg className="orbit" viewBox="0 0 480 150" fill="none">
      <defs><linearGradient id="fade-orbit"><stop stopColor="#58dab1" stopOpacity="0"/>
        <stop offset=".5" stopColor="#88e4d5" stopOpacity=".65"/><stop offset="1" stopColor="#7ba6f8" stopOpacity="0"/></linearGradient></defs>
      <g stroke="url(#fade-orbit)" strokeWidth=".85">
        <ellipse cx="240" cy="77" rx="220" ry="42" transform="rotate(-8 240 77)" />
        <ellipse cx="240" cy="77" rx="220" ry="42" transform="rotate(8 240 77)" strokeDasharray="3 5"/>
        <ellipse cx="240" cy="75" rx="190" ry="53" opacity=".35"/>
      </g>
      {[[77,81],[113,39],[162,119],[204,23],[280,124],[344,32],[390,96],[408,56]].map(([x,y],i)=>
        <circle key={i} cx={x} cy={y} r={i%3 === 0 ? 2.6 : 1.7} fill={i < 3 ? '#eaa884' : i > 5 ? '#80baff':'#65d9b4'}/>)}
    </svg>
    {(['claude','chatgpt','gemini'] as const).map(id => <span className={'agent-tile '+id} key={id}>
      <AgentMark id={id} size={id === 'chatgpt' ? 48 : 37}/>
    </span>)}
  </div>;
}
