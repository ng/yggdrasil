-- Keep inbox, cleanup and active-work queries independent of older event history.
-- Existing clients can continue writing while the new UI rolls out.
CREATE INDEX idx_events_message_sender_time ON events (agent_id, created_at DESC)
    WHERE event_kind = 'message';
CREATE INDEX idx_events_stale_expiry ON events (created_at)
    WHERE event_kind = 'agent_stale_warning';
CREATE INDEX idx_agents_directory ON agents (user_id, updated_at DESC)
    WHERE archived_at IS NULL;
