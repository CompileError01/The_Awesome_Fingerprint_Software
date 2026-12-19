# Synchronisation (main Pi ⇄ door Pis)

The **main Pi** (server) owns all data. Each **door Pi** keeps a copy of what it
needs, so it keeps working when the network is down. The copy is kept up to date by:

1. **Revision** – a number on the server that goes up with every change.
2. **Push** – the server tells the doors "something changed" (best effort).
3. **Pull** – a door fetches what it is missing and applies it.
4. **Report** – the door tells the server which revision it now has.
5. **Poll** – the door also checks the revision by itself, so it catches up after being offline.

The server never sends data on its own. The door always asks for it.

---

## Authentication: the shared secret

Every route between server and doors (both directions) needs the header

```
Authorization: Bearer <secret>
```

The secret is **one string shared by the server and all doors**.

- The server reads it from the environment variable `TAFS_DOOR_SECRET`, or else
  from `Backend/door_secret.txt`.
- If neither exists the server creates the file with a random secret on first start
  (and prints a message). The file is not committed to git.
- Copy the contents of that file to every door Pi. Anyone with the secret can download
  fingerprint templates, so keep it private. To change it: replace it on the server
  and on every door.
- Requests with a missing or wrong secret get `401 Unauthorized`.
- Always use https (see the mkcert note in `Post it notes`).

The panel (browser) does **not** use the secret, it uses the login cookie.

---

## The revision

- Stored on the server in `Database/Sync/revision.txt`, starts at 0.
- Raised by 1 for every change that doors care about: user added/edited/deleted,
  door added/deleted, fingerprint enrolled/removed, and the "Update doors" button.
- Doors remember the revision they last applied. `door revision < server revision`
  means the door is behind.

---

## Routes

### Server → door
| Route | Meaning |
|---|---|
| `GET /get-update/<door_id>` on the door, port 8000 | "Your data is outdated." Answer `200` immediately, then do the update in the background. Sent with the secret. |

The server calls this on the `ip_addr` of every door. If a door cannot be reached the
server only writes it to `Conf.log` and does not retry; the door catches up by polling.

### Door → server (all need the secret)
| Route | Answer |
|---|---|
| `GET /sync/revision` | the current revision, e.g. `7` |
| `GET /sync/manifest/<door_id>` | the manifest (below). `404` for an unknown door |
| `GET /sync/fingerprint/<finger_id>` | the raw template bytes. `404` if it does not exist |
| `POST /update-finished/<door_id>/<revision>` | the door applied this revision. `200`, or `404` for an unknown door |
| `POST /update-error/<door_id>` | the update failed. The body is the error text. `200`, or `404` |

### Panel (needs login)
| Route | Meaning |
|---|---|
| `POST /update-doors` | Same as a change: raises the revision and tells all doors (button **Update doors** on the Doors page) |
| `GET /sync/state` | Current revision and what each door last reported (shown in the **Data** column of the Dashboard) |

---

## The manifest

`GET /sync/manifest/<door_id>` returns only what **that door** needs: the users who
may open it, with just their entry for this door, and the fingers of those users.

```json
{
  "revision": 7,
  "doorId": 1,
  "users": [
    {
      "id": 1,
      "isGroupLeader": true,
      "expiresOn": null,
      "openDuration": 495,
      "access": {
        "doorId": 1,
        "alwaysAllowed": true,
        "schedule": [ { "enabled": false, "start": "09:00", "end": "17:00" }, "... 7 days, Monday first ..." ]
      },
      "fingerIds": [1, 4]
    }
  ],
  "fingers": [
    { "id": 1, "userId": 1, "sha256": "5891b5b5…" },
    { "id": 4, "userId": 1, "sha256": "e3b0c442…" }
  ]
}
```

- Names and the admin flag are **not** included, the door does not need them.
- `expiresOn` is `YYYY-MM-DD` or `null`. **The door must check it itself** (and the
  schedule), so an expired user is denied even when the network is down.
- A finger is only listed if its template file exists on the server.
- `sha256` is the hash of the template, written as lowercase hex.

---

## What a door has to do

**On `GET /get-update` and also at boot and every few minutes (e.g. 5):**

```
1. GET /sync/revision.  If it equals the revision you already have: stop.
2. GET /sync/manifest/<your door id>.      (remember manifest.revision)
3. For every finger in manifest.fingers:
       if you have no template with that id, or its sha256 differs:
           GET /sync/fingerprint/<id>  and check that its sha256 matches.
4. Build the new data in a NEW folder (users + the templates; reuse unchanged
   templates from the old folder).
5. Swap: rename the current folder to "backup", then the new folder to current.
6. POST /update-finished/<your door id>/<manifest.revision>
```

If **anything** fails (network, hash mismatch, disk): do not swap, keep the old data,
and `POST /update-error/<your door id>` with a short error text. The door keeps working
with the old data. It will try again at the next poll.

Use `manifest.revision` (not the number from step 1) when reporting. If the data changed
while the door was reading, the door ends up one revision behind and is notified again.
Nothing can be lost that way.

---

## What the dashboard shows

| Text | Meaning |
|---|---|
| Up to date (revision N) | the door reported the current revision |
| Behind (revision N of M) | the door has an older revision |
| Last update failed: … | the last report was an error |
| Never synchronised | the door never reported anything |

A door that is simply switched off shows "Behind" until it comes back and polls.

---

## Example (enrolling a finger)

```
panel → server   enroll finished (door uploads the template)
server           revision 6 → 7, tells every door:
server → door 1  GET  /get-update/1
door 1 → server  GET  /sync/revision                 → 7   (it has 6)
door 1 → server  GET  /sync/manifest/1               → revision 7, finger 4 is new
door 1 → server  GET  /sync/fingerprint/4            → bytes
door 1           builds the new folder, swaps it in
door 1 → server  POST /update-finished/1/7
dashboard        door 1: Up to date (revision 7)
```

## Files on the server

```
Database/Sync/revision.txt   the revision
Database/Sync/state.json     what each door last reported
Database/Fingerprints/*.bin  the templates
Backend/door_secret.txt      the shared secret
```
Everything in `Database/Sync/` and the secret file are ignored by git.
