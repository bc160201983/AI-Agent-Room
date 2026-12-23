import { AppSettings, ProviderId, AgentRole } from './types';
import { PROVIDER_IDS } from './pricing';

export function orderedTeam(settings: AppSettings) {
  return PROVIDER_IDS.map(id => settings.providers[id]).filter(cfg => cfg.enabled)
    .sort((a,b) => a.fallbackPriority - b.fallbackPriority);
}

export function pipelineTeam(settings: AppSettings) {
  const team = orderedTeam(settings);
  if (!team.length) throw new Error('Connect an agent in Settings.');
  function pick(roles: AgentRole[], index: number) {
    for (const role of roles) {
      const match = team.find(cfg => cfg.role === role);
      if (match) return match;
    }
    return team[Math.min(index,team.length - 1)];
  }
  return [pick(['architect','researcher'],0), pick(['builder','general'],1), pick(['reviewer','debugger'],2)];
}

export function resolveLead(settings: AppSettings, preferred: ProviderId) {
  return settings.providers[preferred].enabled ? preferred : orderedTeam(settings)[0]?.id ?? preferred;
}
