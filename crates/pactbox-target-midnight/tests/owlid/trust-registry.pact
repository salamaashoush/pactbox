;; OwlID Trust Registry — Idiomatic Pact 5 port for Midnight Ledger 9.
;;
;; Consolidates issuer management and credential revocation into a single
;; authoritative on-chain trust anchor, exposing witness-free query circuits
;; (`is-trusted-by-hash`, `is-revoked`, ...) called cross-contract by
;; `identity-registry` and `predicate-registry`.

(module trust-registry GOV
  @model [(target 'midnight)]

  (defcap GOV () true)

  (defenum issuer-status inactive active deactivated)
  (defenum credential-status active revoked suspended)

  ;; ── Governance & pause state ───────────────────────────────────────────────
  (defledger owner-guard:(cell guard))
  (defledger paused:(cell bool))

  ;; ── Trusted Issuers ledger ─────────────────────────────────────────────────
  (defledger issuer-count:counter)
  (defledger issuer-statuses:(map bytes32 issuer-status))
  (defledger issuer-keys:(map bytes32 bytes32))
  (defledger issuer-names:(map bytes32 bytes32))
  (defledger registered-issuers:(set bytes32))

  ;; ── Credential Revocations ledger ──────────────────────────────────────────
  (defledger credential-statuses:(map bytes32 credential-status))
  (defledger credential-issuers:(map bytes32 bytes32))
  (defledger credential-reasons:(map bytes32 bytes32))
  (defledger revoked-credentials:(set bytes32))
  (defledger revoked-tree:(historic-merkle-tree 32 bytes32))
  (defledger revocation-count:counter)

  (definit ()
    (ledger.set owner-guard (read-keyset 'initial-owner))
    (ledger.set paused false))

  ;; ── Internal helpers ───────────────────────────────────────────────────────
  (defun assert-owner:bool ()
    @model [(private)]
    (enforce-guard (ledger.read owner-guard))
    true)

  (defun assert-not-paused:bool ()
    @model [(private)]
    (enforce (not (ledger.read paused)) "Contract is paused")
    true)

  ;; Domain-tagged issuer key hash matching OwlID DOMAIN_SEPARATION.md §1 tag 16.
  (defun issuer-key-hash:bytes32 (public-key:bytes32)
    @model [(private)]
    (zk.persistent-hash ["owlid:issuer:key:" public-key]))

  ;; ── Issuer management ──────────────────────────────────────────────────────
  (defcircuit register-issuer:unit (public-key:bytes32 name:bytes32)
    (assert-owner)
    (assert-not-paused)
    (enforce (!= public-key "") "Invalid zero public key")
    (let ((key-hash (issuer-key-hash public-key)))
      (when (ledger.has? issuer-statuses key-hash)
        (let ((current (ledger.get issuer-statuses key-hash)))
          (enforce (!= current issuer-status.active) "Issuer already active")
          (enforce (!= current issuer-status.deactivated) "Use reactivate-issuer to reactivate")))
      (ledger.put issuer-statuses key-hash issuer-status.active)
      (ledger.put issuer-keys key-hash public-key)
      (ledger.put issuer-names key-hash name)
      (unless (ledger.has? registered-issuers key-hash)
        (ledger.commit! registered-issuers key-hash)
        (ledger.inc issuer-count 1))))

  (defcircuit deactivate-issuer:unit (key-hash:bytes32)
    (assert-owner)
    (assert-not-paused)
    (enforce (ledger.has? issuer-statuses key-hash) "Issuer not found")
    (enforce (= (ledger.get issuer-statuses key-hash) issuer-status.active) "Issuer not active")
    (ledger.put issuer-statuses key-hash issuer-status.deactivated))

  (defcircuit reactivate-issuer:unit (key-hash:bytes32)
    (assert-owner)
    (assert-not-paused)
    (enforce (ledger.has? issuer-statuses key-hash) "Issuer not found")
    (enforce (= (ledger.get issuer-statuses key-hash) issuer-status.deactivated) "Issuer not deactivated")
    (ledger.put issuer-statuses key-hash issuer-status.active))

  ;; Witness-free cross-contract callable issuer queries.
  (defcircuit is-trusted:bool (public-key:bytes32)
    (let ((key-hash (issuer-key-hash public-key)))
      (if (not (ledger.has? issuer-statuses key-hash))
        false
        (= (ledger.get issuer-statuses key-hash) issuer-status.active))))

  (defcircuit is-trusted-by-hash:bool (key-hash:bytes32)
    (if (not (ledger.has? issuer-statuses key-hash))
      false
      (= (ledger.get issuer-statuses key-hash) issuer-status.active)))

  (defcircuit get-issuer-status:issuer-status (key-hash:bytes32)
    (if (not (ledger.has? issuer-statuses key-hash))
      issuer-status.inactive
      (ledger.get issuer-statuses key-hash)))

  (defcircuit get-issuer-key:bytes32 (key-hash:bytes32)
    (enforce (ledger.has? issuer-keys key-hash) "Issuer not found")
    (ledger.get issuer-keys key-hash))

  ;; ── Credential revocation management ───────────────────────────────────────
  (defcircuit revoke:unit (root-hash:bytes32 issuer-hash:bytes32 reason:bytes32)
    (assert-owner)
    (assert-not-paused)
    (enforce (not (= root-hash "")) "Invalid zero root hash")
    (when (ledger.has? credential-statuses root-hash)
      (enforce (!= (ledger.get credential-statuses root-hash) credential-status.revoked) "Credential already revoked"))
    (ledger.put credential-statuses root-hash credential-status.revoked)
    (ledger.put credential-issuers root-hash issuer-hash)
    (ledger.put credential-reasons root-hash reason)
    (unless (ledger.has? revoked-credentials root-hash)
      (ledger.commit! revoked-credentials root-hash))
    (ledger.commit! revoked-tree root-hash)
    (ledger.inc revocation-count 1))

  (defcircuit suspend:unit (root-hash:bytes32 issuer-hash:bytes32 reason:bytes32)
    (assert-owner)
    (assert-not-paused)
    (enforce (not (= root-hash "")) "Invalid zero root hash")
    (when (ledger.has? credential-statuses root-hash)
      (let ((current (ledger.get credential-statuses root-hash)))
        (enforce (!= current credential-status.revoked) "Cannot suspend a revoked credential")
        (enforce (!= current credential-status.suspended) "Credential already suspended")))
    (ledger.put credential-statuses root-hash credential-status.suspended)
    (ledger.put credential-issuers root-hash issuer-hash)
    (ledger.put credential-reasons root-hash reason)
    (unless (ledger.has? revoked-credentials root-hash)
      (ledger.commit! revoked-credentials root-hash))
    (ledger.commit! revoked-tree root-hash)
    (ledger.inc revocation-count 1))

  (defcircuit reactivate:unit (root-hash:bytes32 issuer-hash:bytes32)
    (assert-owner)
    (assert-not-paused)
    (enforce (ledger.has? credential-statuses root-hash) "Credential not found")
    (enforce (= (ledger.get credential-statuses root-hash) credential-status.suspended)
      "Only suspended credentials can be reactivated")
    (enforce (= (ledger.get credential-issuers root-hash) issuer-hash) "Issuer mismatch")
    (ledger.put credential-statuses root-hash credential-status.active)
    (ledger.remove! credential-reasons root-hash)
    (ledger.remove! revoked-credentials root-hash))

  ;; Witness-free cross-contract callable revocation queries.
  (defcircuit is-revoked:bool (root-hash:bytes32)
    (if (not (ledger.has? credential-statuses root-hash))
      false
      (let ((status (ledger.get credential-statuses root-hash)))
        (or (= status credential-status.revoked) (= status credential-status.suspended)))))

  (defcircuit get-status:credential-status (root-hash:bytes32)
    (if (not (ledger.has? credential-statuses root-hash))
      credential-status.active
      (ledger.get credential-statuses root-hash)))

  (defcircuit get-issuer:bytes32 (root-hash:bytes32)
    (enforce (ledger.has? credential-issuers root-hash) "Credential not found")
    (ledger.get credential-issuers root-hash))

  (defcircuit prove-revocation-inclusion:unit (root-hash:bytes32)
    (enforce (zk.merkle-member (ledger.read revoked-tree) root-hash) "revocation not in historic tree"))

  ;; ── Governance ─────────────────────────────────────────────────────────────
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
