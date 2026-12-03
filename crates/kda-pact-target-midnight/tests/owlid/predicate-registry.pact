;; OwlID Unified Predicate Registry — Idiomatic Pact 5 port for Midnight Ledger 9.
;;
;; Consolidates all 7 ZK predicate attestation circuits sharing one attestation
;; ledger (`attestations`, `attest-tree`, `attest-count`), one anti-replay
;; `nullifiers` set, and cross-contract revocation checks against `trust-registry`.

(interface trust-registry
  (defun is-revoked:bool (root-hash:bytes32))
)

(module predicate-registry GOV
  @model [(target 'midnight)]

  (defcap GOV () true)

  ;; ── Governance, pause & cross-contract anchor ──────────────────────────────
  (defledger owner-guard:(cell guard))
  (defledger paused:(cell bool))
  (defledger trust-registry-cell:module{trust-registry})

  ;; ── Shared attestation & anti-replay ledger ────────────────────────────────
  (defledger attestations:(set bytes32))
  (defledger attest-tree:(historic-merkle-tree 32 bytes32))
  (defledger attest-count:counter)
  (defledger nullifiers:(nullifier bytes32))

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

  (defun assert-not-revoked:bool (owl-root:bytes32)
    @model [(private)]
    (let ((tr:module{trust-registry} (ledger.read trust-registry-cell)))
      (enforce (not (tr::is-revoked owl-root)) "Credential is revoked or suspended"))
    true)

  (defun key-of:bytes32 (tag:bytes32 root-hash:bytes32 param:bytes32)
    @model [(private)]
    (zk.persistent-hash [tag root-hash param]))

  (defun record:bool (key:bytes32)
    @model [(private)]
    (unless (ledger.has? attestations key)
      (ledger.commit! attestations key)
      (ledger.commit! attest-tree key)
      (ledger.inc attest-count 1))
    true)

  ;; ── 1. Age >= threshold ────────────────────────────────────────────────────
  (defcircuit attest-age-gte:unit
    (owl-root:bytes32 threshold:u16 as-of-ymd:u32 (witness dob:u32 claim-salt:bytes32))
    (assert-not-paused)
    (enforce (!= owl-root "") "zero owlRoot")
    (enforce (<= threshold 150) "threshold out of range")
    (assert-not-revoked owl-root)
    (let ((leaf (zk.persistent-hash ["birthdate" dob claim-salt])))
      (enforce (zk.merkle-member owl-root leaf) "owl_root mismatch"))
    (let ((cutoff (- as-of-ymd (* threshold 10000))))
      (enforce (<= dob cutoff) "age below threshold"))
    (let ((param (zk.persistent-hash [threshold as-of-ymd])))
      (record (key-of "owlid:attest:age:" owl-root param))))

  ;; ── 2. Age in [min-age, max-age] ───────────────────────────────────────────
  (defcircuit attest-age-range:unit
    (owl-root:bytes32 min-age:u16 max-age:u16 as-of-ymd:u32 (witness dob:u32 claim-salt:bytes32))
    (assert-not-paused)
    (enforce (!= owl-root "") "zero owlRoot")
    (enforce (<= min-age max-age) "min must be <= max")
    (enforce (<= max-age 150) "maxAge out of range")
    (assert-not-revoked owl-root)
    (let ((leaf (zk.persistent-hash ["birthdate" dob claim-salt])))
      (enforce (zk.merkle-member owl-root leaf) "owl_root mismatch"))
    (let ((cutoff-min (- as-of-ymd (* min-age 10000)))
          (cutoff-max (- as-of-ymd (* max-age 10000))))
      (enforce (<= dob cutoff-min) "age below minimum")
      (enforce (>= dob cutoff-max) "age above maximum"))
    (let ((param (zk.persistent-hash [min-age max-age as-of-ymd])))
      (record (key-of "owlid:attest:agerng:" owl-root param))))

  ;; ── 3. Email verified ──────────────────────────────────────────────────────
  (defcircuit attest-email-verified:unit
    (owl-root:bytes32 (witness email-verified-flag:u8 claim-salt:bytes32))
    (assert-not-paused)
    (enforce (!= owl-root "") "zero owlRoot")
    (assert-not-revoked owl-root)
    (let ((leaf (zk.persistent-hash ["email_verified" email-verified-flag claim-salt])))
      (enforce (zk.merkle-member owl-root leaf) "owl_root mismatch"))
    (enforce (>= email-verified-flag 1) "email not verified by provider")
    (record (key-of "owlid:attest:email:" owl-root "")))

  ;; ── 4. KYC level >= threshold ──────────────────────────────────────────────
  (defcircuit attest-kyc-gte:unit
    (owl-root:bytes32 threshold:u8 (witness kyc-level:u8 claim-salt:bytes32))
    (assert-not-paused)
    (enforce (!= owl-root "") "zero owlRoot")
    (assert-not-revoked owl-root)
    (let ((leaf (zk.persistent-hash ["verification_level" kyc-level claim-salt])))
      (enforce (zk.merkle-member owl-root leaf) "owl_root mismatch"))
    (enforce (>= kyc-level threshold) "kyc below threshold")
    (let ((param (zk.persistent-hash [threshold])))
      (record (key-of "owlid:attest:kyc:" owl-root param))))

  ;; ── 5. Nationality in verifier-salted allowed set ──────────────────────────
  (defcircuit attest-nationality-in:unit
    (owl-root:bytes32
     set-hash:bytes32
     (witness nationality-code:bytes32 verifier-id-hash:bytes32 allowed-root:bytes32 claim-salt:bytes32))
    (assert-not-paused)
    (enforce (!= owl-root "") "zero owlRoot")
    (enforce (!= set-hash "") "zero setHash")
    (assert-not-revoked owl-root)
    (enforce (!= nationality-code "") "no nationality in credential")
    (enforce (!= verifier-id-hash "") "missing verifierIdHash")
    (let ((leaf (zk.persistent-hash ["nationality" nationality-code claim-salt])))
      (enforce (zk.merkle-member owl-root leaf) "owl_root mismatch"))
    (enforce (zk.merkle-member allowed-root nationality-code) "merkle path leaf != nationality")
    (let ((computed (zk.persistent-hash [(zk.disclose verifier-id-hash) (zk.disclose allowed-root)])))
      (enforce (= set-hash computed) "setHash mismatch"))
    (record (key-of "owlid:attest:nat:" owl-root set-hash)))

  ;; ── 6. Unique personhood (anti-replay nullifier) ───────────────────────────
  (defcircuit attest-unique-personhood:unit
    (owl-root:bytes32 epoch:bytes32 app-id:bytes32 (witness personhood-secret:bytes32 claim-salt:bytes32))
    (assert-not-paused)
    (enforce (!= owl-root "") "zero owlRoot")
    (assert-not-revoked owl-root)
    (let ((leaf (zk.persistent-hash ["personhoodSecret" personhood-secret claim-salt])))
      (enforce (zk.merkle-member owl-root leaf) "owl_root mismatch"))
    (let ((nul (zk.disclose (zk.persistent-hash ["owlid:nullifier:uniq:" personhood-secret epoch app-id]))))
      (enforce (not (ledger.has? nullifiers nul)) "personhood replay")
      (ledger.spend! nullifiers nul))
    (let ((param (zk.persistent-hash [epoch app-id])))
      (record (key-of "owlid:attest:uniq:" owl-root param))))

  ;; ── 7. Residency in verifier-salted allowed set ────────────────────────────
  (defcircuit attest-residency-in:unit
    (owl-root:bytes32
     set-hash:bytes32
     (witness resident-country:bytes32 verifier-id-hash:bytes32 allowed-root:bytes32 claim-salt:bytes32))
    (assert-not-paused)
    (enforce (!= owl-root "") "zero owlRoot")
    (enforce (!= set-hash "") "zero setHash")
    (assert-not-revoked owl-root)
    (enforce (!= resident-country "") "no residence country in credential")
    (enforce (!= verifier-id-hash "") "missing verifierIdHash")
    (let ((leaf (zk.persistent-hash ["residentCountry" resident-country claim-salt])))
      (enforce (zk.merkle-member owl-root leaf) "owl_root mismatch"))
    (enforce (zk.merkle-member allowed-root resident-country) "merkle path leaf != residence country")
    (let ((computed (zk.persistent-hash [(zk.disclose verifier-id-hash) (zk.disclose allowed-root)])))
      (enforce (= set-hash computed) "setHash mismatch"))
    (record (key-of "owlid:attest:resin:" owl-root set-hash)))

  ;; ── Shared query + governance ──────────────────────────────────────────────
  (defcircuit is-attested:bool (key:bytes32)
    (ledger.has? attestations key))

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
