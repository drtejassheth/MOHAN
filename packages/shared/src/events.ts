// Domain event envelope (FLOW-01). Payloads stay minimal; consumers fetch detail via authorized APIs.
export interface EventEnvelope<P = Record<string, unknown>> {
  eventId: string;
  type: string;
  schemaVersion: number;
  occurredAt: string; // ISO-8601 UTC
  recordedAt: string; // ISO-8601 UTC
  orgId: string;
  facilityId: string;
  aggregateType: string;
  aggregateId: string;
  aggregateVersion: number;
  actorRef: string; // user:<id> or service:<name>
  correlationId: string;
  causationId: string | null;
  originCode: string; // ring subdivision that emitted the event
  targetCode: string | null; // ring subdivision responsible, when routed
  payload: P;
}

export const EVENT_TYPES = {
  ItemCreated: 'ItemCreated',
  TaskCreated: 'TaskCreated',
  TaskTransitioned: 'TaskTransitioned',
  BreakGlassActivated: 'BreakGlassActivated',
} as const;
