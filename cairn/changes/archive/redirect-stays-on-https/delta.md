---
cairn: delta
change: redirect-stays-on-https
---

## ADDED Requirements

## MODIFIED Requirements

### Requirement: A redirect is followed only as the host decides

`http_redirect_follow` SHALL also never ask and never follow a redirect from an `https` request to a target of any other scheme, whatever the coroutine proposes and the host would decide, so that neither the credentials nor the request leave in clear; `https` to `https` and `http` to `https` SHALL ask as any other redirect.

#### Scenario: A redirect leaving https
- GIVEN a GET to an `https` URL answered with a redirect to an `http` URL, its host deciding `FollowWithAuth` to anything it is asked
- WHEN the coroutine looks at the response
- THEN the host is never asked and nothing is followed

## REMOVED Requirements
