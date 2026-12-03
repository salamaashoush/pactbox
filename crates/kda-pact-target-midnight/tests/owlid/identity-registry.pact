;; OwlID Identity Registry — Idiomatic Pact 5 port for Midnight Ledger 9.
;;
;; Anchors DIDs and credential commitments on-chain without storing raw PII.
;; Invokes `trust-registry` cross-contract via a stored `ModRef` ledger cell
;; and supports permissionless `blockTimeGreaterThan` commitment expiry.

(interface trust-registry
  (defun is-trusted-by-hash:bool (key-hash:bytes32))
  (defun is-revoked:bool (root-hash:bytes32))
)

(module identity-registry GOV
  @model [(target 'midnight)]

  (defcap GOV () true)

  (defenum commitment-status inactive active expired)

  ;; ── Governance, pause & cross-contract anchor ──────────────────────────────
  (defledger owner-guard:(cell guard))
  (defledger paused:(cell bool))
  (defledger trust-registry-cell:module{trust-registry})

  ;; ── Identity commitments ledger ────────────────────────────────────────────
  (defledger commitments:(map bytes32 bytes32))
  (defledger commitment-statuses:(map bytes32 commitment-status))
  (defledger commitment-issuers:(map bytes32 bytes32))
  (defledger commitment-expiries:(map bytes32 time))
  (defledger did-owners:(map bytes32 bytes32))
  (defledger registered-commitments:(set bytes32))
  (defledger identity-count:counter)

  (definit (initial-trust-registry:module{trust-registry})
    (ledger.set owner-guard (read-keyset 'initial-owner))
    (ledger.set paused false)
    (ledger.set trust-registry-cell initial-trust-registry))

  ;; ── Internal helpers ───────────────────────────────────────────────────────
  (defun assert-owner:bool ()
    @model [(private)]
    (enforce-guard (ledger.read owner-guard))
    true)

  (defun assert-not-paused:bool ()
    @model [(private)]
    (enforce (not (ledger.read paused)) "Contract is paused")
    true)

  (defun derive-owner-hash:bytes32 (sk:bytes32)
    @model [(private)]
    (zk.persistent-hash ["owlid:did:owner:" sk]))

  ;; ── Identity registration & updates ────────────────────────────────────────
  (defcircuit register-identity:unit
    (did-hash:bytes32 commitment:bytes32 issuer-key-hash:bytes32 (witness owner-sk:bytes32))
    (assert-not-paused)
    (enforce (!= did-hash "") "Invalid zero DID hash")
    (enforce (!= commitment "") "Invalid zero commitment")
    (enforce (!= issuer-key-hash "") "Invalid zero issuer hash")
    (let ((tr:module{trust-registry} (ledger.read trust-registry-cell)))
      (enforce (tr::is-trusted-by-hash issuer-key-hash) "Issuer is not trusted")
      (enforce (not (tr::is-revoked commitment)) "Commitment is revoked"))
    (when (ledger.has? commitment-statuses did-hash)
      (enforce (not (= (ledger.get commitment-statuses did-hash) commitment-status.active))
        "DID already has active commitment"))
    (let ((owner-hash (zk.disclose (derive-owner-hash owner-sk))))
      (ledger.put commitments did-hash commitment)
      (ledger.put commitment-statuses did-hash commitment-status.active)
      (ledger.put commitment-issuers did-hash issuer-key-hash)
      (ledger.put did-owners did-hash owner-hash)
      (unless (ledger.has? registered-commitments commitment)
        (ledger.commit! registered-commitments commitment))
      (ledger.inc identity-count 1)))

  (defcircuit update-commitment:unit
    (did-hash:bytes32 new-commitment:bytes32 issuer-key-hash:bytes32 (witness owner-sk:bytes32))
    (assert-not-paused)
    (enforce (!= new-commitment "") "Invalid zero commitment")
    (enforce (ledger.has? commitments did-hash) "DID not found")
    (enforce (= (ledger.get commitment-statuses did-hash) commitment-status.active) "Commitment not active")
    (let ((tr:module{trust-registry} (ledger.read trust-registry-cell)))
      (enforce (tr::is-trusted-by-hash issuer-key-hash) "Issuer is not trusted")
      (enforce (not (tr::is-revoked new-commitment)) "Commitment is revoked"))
    (let ((owner-hash (derive-owner-hash owner-sk)))
      (enforce (= (ledger.get did-owners did-hash) owner-hash) "Not the DID owner"))
    (ledger.put commitments did-hash new-commitment)
    (ledger.put commitment-issuers did-hash issuer-key-hash)
    (unless (ledger.has? registered-commitments new-commitment)
      (ledger.commit! registered-commitments new-commitment)))

  (defcircuit admin-update-commitment:unit
    (did-hash:bytes32 new-commitment:bytes32 issuer-key-hash:bytes32)
    (assert-owner)
    (enforce (ledger.has? commitments did-hash) "DID not found")
    (let ((tr:module{trust-registry} (ledger.read trust-registry-cell)))
      (enforce (tr::is-trusted-by-hash issuer-key-hash) "Issuer is not trusted"))
    (ledger.put commitments did-hash new-commitment)
    (ledger.put commitment-statuses did-hash commitment-status.active)
    (ledger.put commitment-issuers did-hash issuer-key-hash)
    (unless (ledger.has? registered-commitments new-commitment)
      (ledger.commit! registered-commitments new-commitment)))

  ;; ── Expiry management (permissionless Ledger 9 blockTimeGt) ────────────────
  (defcircuit set-commitment-expiry:unit (did-hash:bytes32 expires-at:time)
    (assert-owner)
    (enforce (ledger.has? commitments did-hash) "DID not found")
    (ledger.put commitment-expiries did-hash expires-at))

  (defcircuit expire-if-past-deadline:unit (did-hash:bytes32)
    (enforce (ledger.has? commitments did-hash) "DID not found")
    (enforce (= (ledger.get commitment-statuses did-hash) commitment-status.active) "Commitment not active")
    (enforce (ledger.has? commitment-expiries did-hash) "No expiry configured")
    (let ((deadline (ledger.get commitment-expiries did-hash)))
      (enforce (> (at 'block-time (chain-data)) deadline) "Commitment has not expired yet"))
    (ledger.put commitment-statuses did-hash commitment-status.expired))

  (defcircuit expire-commitment:unit (did-hash:bytes32)
    (assert-owner)
    (enforce (ledger.has? commitments did-hash) "DID not found")
    (enforce (= (ledger.get commitment-statuses did-hash) commitment-status.active) "Commitment not active")
    (ledger.put commitment-statuses did-hash commitment-status.expired))

  ;; ── Queries ────────────────────────────────────────────────────────────────
  (defcircuit is-commitment-registered:bool (commitment:bytes32)
    (ledger.has? registered-commitments commitment))

  (defcircuit get-commitment:bytes32 (did-hash:bytes32)
    (enforce (ledger.has? commitments did-hash) "DID not found")
    (ledger.get commitments did-hash))

  (defcircuit get-commitment-status:commitment-status (did-hash:bytes32)
    (if (not (ledger.has? commitment-statuses did-hash))
      commitment-status.inactive
      (ledger.get commitment-statuses did-hash)))

  (defcircuit get-commitment-issuer:bytes32 (did-hash:bytes32)
    (enforce (ledger.has? commitment-issuers did-hash) "DID not found")
    (ledger.get commitment-issuers did-hash))

  ;; ── Governance ─────────────────────────────────────────────────────────────
  (defcircuit set-trust-registry:unit (new-trust-registry:module{trust-registry})
    (assert-owner)
    (ledger.set trust-registry-cell new-trust-registry))

  (defcircuit pause:unit ()
    (assert-owner)
    (enforce (not (ledger.read paused)) "Contract already paused")
    (ledger.set paused true))

  (defcircuit unpause:unit ()
    (assert-owner)
    (enforce (ledger.read paused) "Contract is not paused")
    (ledger.set paused false))

  (defcircuit transfer-ownership:unit (new-owner:guard)
    (assert-owner)
    (ledger.set owner-guard new-owner))

  (defcircuit owner:guard ()
    (ledger.read owner-guard))

  (defcircuit is-paused:bool ()
    (ledger.read paused))
)
