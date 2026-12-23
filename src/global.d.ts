import type { AgentRoomApi } from '../electron/preload';

declare global {
  interface Window {
    agentRoom: AgentRoomApi;
  }
}

export {};
