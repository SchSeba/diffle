import { ServerMessageSchema, type ServerMessage } from '@/shared/protocol.js';

/** A local server answers the upgrade in milliseconds; one that has not after this is hung. */
const CONNECT_TIMEOUT_MS = 2000;

/**
 * Auto-reconnecting WebSocket for server pushes. `onOpen` fires on every connection, the first
 * included: pushes are not replayed, so the caller resyncs there, and fetching only once the
 * socket is subscribed is what makes the resync authoritative. `onLost` fires once per dropped
 * connection, before the retries begin; the next `onOpen` ends the outage. An attempt that has
 * not opened after `CONNECT_TIMEOUT_MS` is abandoned and retried. A server shutdown closes the
 * tab when the browser permits it; otherwise it keeps reconnecting.
 */
export function connectPushSocket(
  openSocket: () => WebSocket,
  onMessage: (msg: ServerMessage) => void,
  onOpen: () => void,
  onLost: () => void,
): () => void {
  let ws: WebSocket | null = null;
  let closed = false;
  let delay = 500;
  let connected = false;
  const open = () => {
    if (closed) return;
    const socket = openSocket();
    ws = socket;
    // Firefox holds back every other socket to this host while one connects, for up to 20 s if the
    // server hangs (a frozen diffle): other diffle tabs and localhost apps must not wait that long.
    const abandon = setTimeout(() => socket.close(), CONNECT_TIMEOUT_MS);
    ws.onopen = () => {
      clearTimeout(abandon);
      delay = 500;
      connected = true;
      onOpen();
    };
    ws.onmessage = (e) => {
      try {
        onMessage(ServerMessageSchema.parse(JSON.parse(String(e.data))));
      } catch {
        /* ignore malformed */
      }
    };
    ws.onclose = (event) => {
      clearTimeout(abandon);
      if (closed) return;
      // 1001 (Going Away) distinguishes a deliberate shutdown from a broken connection.
      // Manually opened tabs may refuse to close; keep the outage screen and retries for those.
      if (event.code === 1001) window.close();
      if (connected) {
        connected = false;
        onLost();
      }
      setTimeout(open, delay);
      delay = Math.min(delay * 2, 10_000);
    };
  };
  open();
  return () => {
    closed = true;
    ws?.close();
  };
}
