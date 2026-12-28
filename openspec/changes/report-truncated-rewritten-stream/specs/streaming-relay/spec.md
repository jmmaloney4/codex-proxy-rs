## MODIFIED Requirements

### Requirement: A rewritten stream ends with the sentinel
The proxy SHALL send the sentinel as the last event of every rewritten stream.

#### Scenario: Upstream sends the sentinel and then another event
- **WHEN** the upstream sends the sentinel followed by another event
- **THEN** the client receives nothing after the sentinel

#### Scenario: The upstream's sentinel comes before the answer is complete
- **WHEN** the upstream sends the sentinel before a completing event
- **THEN** the sentinel is the last event the client receives, and no stream error event precedes it

#### Scenario: Upstream ends without the sentinel
- **WHEN** the upstream closes the stream after a completing event, without sending the sentinel
- **THEN** the sentinel is the last event the client receives, and no stream error event precedes it

#### Scenario: Upstream sends no event
- **WHEN** the upstream closes the stream without sending any event
- **THEN** the sentinel is the last event the client receives, and a stream error event precedes it

#### Scenario: A passed-through chunk carries a finish reason
- **WHEN** a rewritten stream's last event is a chat-completion chunk that carries a finish reason, and the upstream then closes the stream
- **THEN** the sentinel is the last event the client receives, and no stream error event precedes it

### Requirement: A failed rewritten stream reports the failure
When a rewritten stream cannot continue, the proxy SHALL send a stream error event and then the sentinel.

#### Scenario: An event is not valid JSON
- **WHEN** the upstream sends an event whose data is not valid JSON
- **THEN** the client receives a stream error event, then the sentinel, and no other event after that

#### Scenario: The upstream cannot be read
- **WHEN** reading the upstream stream fails
- **THEN** the client receives a stream error event, then the sentinel

#### Scenario: The upstream stops before the answer is complete
- **WHEN** the upstream closes the stream cleanly before a completing event and without sending the sentinel
- **THEN** the client receives a stream error event, then the sentinel, and no other event after that
