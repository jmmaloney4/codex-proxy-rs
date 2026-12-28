# Glossary

## observability

### Added

**Request log line**:
The log line written for each request, carrying its method, target, user agent, response status and time to the response.
_Avoid_: access log, access-log line, request event, request record

**Request span**:
The span recorded for each request, named for the request's method and path.
_Avoid_: server span, http span, request trace, root span

**Trace context**:
The W3C `traceparent` header a client sends to place its request in an existing trace.
_Avoid_: trace parent (that is the caller's span), correlation id, trace id, trace header

**Trace export**:
Sending request spans out of the process over OTLP/HTTP to a collector.
_Avoid_: tracing (that is the whole log and span system), telemetry, OTel, spans being sent

**Collector**:
The service that receives exported spans at an OTLP endpoint.
_Avoid_: backend (already the proxy's own mode), Tempo, Alloy, trace store

**Quota**:
What an upstream answer reports, in its quota headers, about how much of an account's subscription allowance is used.
_Avoid_: rate limit, usage, limits, subscription state

**Quota window**:
One of the periods a quota is reported for, named `primary` and `secondary`.
_Avoid_: subscription window, plan window, limit window, quota period

**Last-observed value**:
The value a gauge keeps from the last upstream answer that reported its quota window.
_Avoid_: cached value, stale value, current quota
