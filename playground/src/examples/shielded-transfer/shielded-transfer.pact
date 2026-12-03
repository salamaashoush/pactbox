;; Kadena ZK (BN254 Groth16 + Shielded Pool) example
;;
;; Proves knowledge of a BN254 Poseidon note preimage and discloses only its
;; nullifier. Try removing `(zk.disclose ...)` on `nullifier` to trigger a live
;; `zk-taint-leak` diagnostic and Monaco quick-fix.

(module shielded-transfer GOVERNANCE
  @doc "BN254 Groth16 shielded note preimage and nullifier circuit for Kadena ZK."
  @model [
    (target "kadena-zk")
    (zk-system "groth16-bn254")
    (nullifier-table nullifiers)
  ]

  (defcap GOVERNANCE () true)

  (defschema nullifier-row
    spent:bool)

  (deftable nullifiers:{nullifier-row})

  (defun prove-spend:integer (commitment:integer recipient-tag:integer)
    @doc "Prove knowledge of a BN254 Poseidon note preimage and disclose its nullifier."
    @model [
      (zk)
      (public commitment recipient-tag)
      (field-bits { 'commitment: 254, 'recipient-tag: 64 })
      (circuit-bound { 'max-constraints: 16384 })
    ]
    (let* ((amount:integer (zk.witness "amount"))
           (blinding:integer (zk.witness "blinding"))
           (owner-secret:integer (zk.witness "owner_secret"))
           (note-commitment:integer (hash-poseidon amount blinding owner-secret))
           (nullifier:integer (zk.commit owner-secret blinding)))
      (enforce (> amount 0) "Amount must be positive")
      (enforce (= note-commitment commitment) "Commitment preimage mismatch")
      (enforce (!= recipient-tag 0) "Recipient tag must be non-zero")
      (zk.checkpoint)
      (zk.disclose nullifier)))

  (defun record-nullifier:bool (nullifier-id:string)
    @doc "Record a verified nullifier in the shielded pool nullifier table."
    (insert nullifiers nullifier-id { "spent": true })
    true)
)
