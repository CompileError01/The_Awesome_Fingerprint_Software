
## Pi side:
``` 
/enroll-start/user_id/finger_id - GET Request at port 8000 
	Starts enrolling one finger. finger_id is chosen by the server
	(see "Fingerprints" below), the Pi just echoes it back later.
	returns 200 OK if enrollment mode was successfully activated
```

``` 
/get-update/id - GET Request at port 8000 
	The server sends this (id = door id) whenever users, doors or
	fingerprints changed. The Pi should answer 200 OK right away and
	then update in the background. See [[Synchronisation]].
```


## Server side:
``` 
/enroll-finished/user_id/finger_id - POST Request at port 8000 
	The Pi POSTS the fingerprint-file (body) to this route.
	Returns 200 OK if the request was successfull,
	404 if the user does not exist,
	409 if finger_id already belongs to another user.
```

``` 
/enroll-error/user_id/finger_id - POST Request at port 8000 
	The Pi POSTS here if an error has occured wether it was 
	the enrollment mode failing or the scanning was not done
	correctly. The body is the error text.
	Returns Status Code 200 OK if the request was successfull
```

## Fingerprints (several per user)

A user can have any number of fingerprints. Each finger has a **finger ID**:

- Finger IDs are numbers starting at 1 and are **unique across all users**
  (the Pi can use them directly as the sensor slot).
- The server picks the ID: the lowest number no user has yet
  (`GET /next-finger-id`, needs login).
- The template is stored as `Database/Fingerprints/<finger_id>.bin`.
- The IDs of a user's fingers are listed in `fingerIds` in `Database/Users/<id>.json`.
  Only the finger routes change this list. Adding or editing a user never does.

Enrolling a finger, step by step:
```
Panel                    Server                      Door Pi
  |-- GET /next-finger-id -->|                            |
  |<-------- 3 --------------|                            |
  |-- GET /enroll-start/<user_id>/3 ------------------>|
  |                          |<- POST /enroll-finished/<user_id>/3 (template)
  |                          |   saves 3.bin, adds 3 to the user's fingerIds,
  |                          |   tells all doors to update
  |-- Refresh (reads /users-data) ...
```
If the scan fails the Pi POSTs to `/enroll-error/<user_id>/3` instead.
Enrolling an ID that already belongs to the same user replaces its template.

Removing a finger (needs login):
```
/delete-finger/user_id/finger_id - DELETE Request at port 8000
	Removes the ID from the user, deletes the template file and tells
	the doors to update. 404 if the user does not have that finger.
```
Deleting a user also deletes all of their templates.

In the panel: open a user with Edit, pick a door and press **Add fingerprint**.
After scanning on the door press **Refresh** to see the new finger.
Each finger has a **Remove** button. Fingers can only be added to users that
are already saved.

**Old data:** before this change a user's `fingerIds` was filled with `[id]` even
if nothing was enrolled, and templates were `Users/<id>.bin`. Those entries are
still valid IDs, so they count as used. Remove or re-enroll them if they are not real.

## Synchronisation (door Pi -> server)
All of these need the header `Authorization: Bearer <shared secret>`.
Full description and JSON formats: [[Synchronisation]].
```
GET  /sync/revision                         - current revision
GET  /sync/manifest/door_id                 - what this door needs
GET  /sync/fingerprint/finger_id            - one template (raw bytes)
POST /update-finished/door_id/revision      - the door applied this revision
POST /update-error/door_id                  - update failed, body = error text
```
Panel only (login cookie):
```
POST /update-doors   - raises the revision and asks all doors to update
GET  /sync/state     - revision and the last report of every door
```

## Logs (backend, port 8000)
```
GET    /logs/<auth|conf>?limit=N - newest entries first (needs login)
DELETE /logs/<auth|conf>         - clears that log (needs login)
POST   /enroll-error/id          - body is the error text, written to Conf.log
```
Files live in `Database/Logs/` as `time<TAB>who<TAB>event` lines and are
trimmed automatically (oldest half dropped) above 512 KB.

## Changing address / port
The panel talks to the backend at the hostname it was opened with, on the
port set in `Frontend/src/config.rs` (`BACKEND_PORT`). Door controllers use `DOOR_PORT` there.
