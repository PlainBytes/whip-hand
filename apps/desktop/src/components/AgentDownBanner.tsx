import { useAppStore } from '../state/store.ts';
import { DismissibleWarning } from './DismissibleWarning.tsx';
import { PbMessageBar } from './PbMessageBar.tsx';

const AGENT_STATUS_MESSAGE: Record<string, string> = {
  connecting: 'Connecting to the whiphand agent…',
  reconnecting: 'The whiphand agent disconnected — reconnecting…',
  down: 'The whiphand agent is unavailable. Restart Whiphand to retry.',
};

export function AgentDownBanner() {
  const agentStatus = useAppStore(state => state.agentStatus);
  if (agentStatus === 'connected') return null;

  const word = `Agent ${agentStatus}`;
  const content = AGENT_STATUS_MESSAGE[agentStatus];

  // "Down" stays put: nothing works until a restart, so hiding it would only
  // hide the reason. The transient states are warnings like any other.
  if (agentStatus === 'down') {
    return (
      <PbMessageBar intent="error" word={word}>{content}</PbMessageBar>
    );
  }
  return <DismissibleWarning dismissKey={`agent:${agentStatus}`} word={word}>{content}</DismissibleWarning>;
}
