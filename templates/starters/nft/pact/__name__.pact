(namespace "{{namespace}}")

(module {{name}} GOVERNANCE
  @doc "Marmalade v2 NFT Studio and atomic fixed-price KDA marketplace."

  (defcap GOVERNANCE ()
    @doc "Upgrading the module requires the project's admin keyset."
    (enforce-keyset "{{namespace}}.admin"))

  (defconst MAX-NAME-LENGTH:integer 80
    @doc "Maximum length of a collection or NFT name.")

  (defconst MAX-URI-LENGTH:integer 4096
    @doc "Maximum length of a token metadata or artwork URI.")

  (defconst MAX-ROYALTY-RATE:decimal 0.25
    @doc "Maximum secondary-sale creator royalty rate (25%).")

  (defconst NFT-POLICIES:object{marmalade-v2.util-v1.concrete-policy-bool}
    { 'non-fungible-policy: true
    , 'royalty-policy: false
    , 'collection-policy: true
    , 'guard-policy: false
    , 'non-updatable-uri-policy: true }
    @doc "Marmalade v2 policies applied to every NFT: 1-of-1 non-fungible, collection-bound, immutable URI.")

  (defschema collection-record
    @doc "Indexed collection metadata backing dApp discovery."
    id:string
    name:string
    size:integer
    creator:string
    minted:integer)

  (defschema nft-record
    @doc "Indexed NFT and marketplace listing state."
    token-id:string
    collection-id:string
    name:string
    uri:string
    creator:string
    owner:string
    owner-guard:guard
    royalty-rate:decimal
    listed-price:decimal
    listed:bool)

  (defschema buy-quote
    @doc "Exact KDA payment breakdown for buying a listed NFT."
    token-id:string
    seller:string
    creator:string
    price:decimal
    royalty:decimal
    seller-payout:decimal)

  (deftable collections:{collection-record})
  (deftable nfts:{nft-record})

  (defcap MARKET_ESCROW:bool (token-id:string)
    @doc "Internal capability guarding the marketplace's Marmalade v2 escrow account for TOKEN-ID."
    true)

  (defcap SELLER:bool (token-id:string seller:string)
    @doc "Authorizes SELLER to cancel an active listing for TOKEN-ID."
    (with-read nfts token-id { 'owner := owner, 'owner-guard := owner-guard }
      (enforce (= owner seller) "Only the listing seller can manage this listing")
      (enforce-guard owner-guard)))

  (defcap COLLECTION_CREATED:bool (collection-id:string name:string size:integer creator:string)
    @doc "Emitted when a Marmalade v2 collection is created."
    @event
    true)

  (defcap NFT_MINTED:bool (token-id:string collection-id:string name:string creator:string royalty-rate:decimal)
    @doc "Emitted when a 1-of-1 Marmalade v2 NFT is minted."
    @event
    true)

  (defcap NFT_LISTED:bool (token-id:string seller:string price:decimal)
    @doc "Emitted when an NFT is escrowed and listed for KDA sale."
    @event
    true)

  (defcap LISTING_CANCELLED:bool (token-id:string seller:string)
    @doc "Emitted when an active listing is cancelled and returned to SELLER."
    @event
    true)

  (defcap NFT_SOLD:bool (token-id:string seller:string buyer:string price:decimal royalty:decimal)
    @doc "Emitted when a listed NFT is purchased for KDA."
    @event
    true)

  (defcap NFT_TRANSFERRED:bool (token-id:string from:string to:string)
    @doc "Emitted when an NFT is transferred directly between accounts."
    @event
    true)

  (defun nft-policies:[module{kip.token-policy-v2}] ()
    @doc "Sorted Marmalade v2 policy list used for token creation."
    (sort (marmalade-v2.util-v1.create-policies NFT-POLICIES)))

  (defun preview-collection-id:string (name:string creator-guard:guard)
    @doc "Computes the deterministic Marmalade v2 collection id for NAME and CREATOR-GUARD."
    (marmalade-v2.collection-policy-v1.create-collection-id name creator-guard))

  (defun preview-token-id:string (uri:string creator-guard:guard)
    @doc "Computes the deterministic Marmalade v2 token id for URI and CREATOR-GUARD."
    (marmalade-v2.ledger.create-token-id
      { 'uri: uri
      , 'precision: 0
      , 'policies: (nft-policies) }
      creator-guard))

  (defun escrow-guard:guard (token-id:string)
    @doc "Capability guard protecting the marketplace's Marmalade v2 escrow account for TOKEN-ID."
    (create-capability-guard (MARKET_ESCROW token-id)))

  (defun escrow-account:string (token-id:string)
    @doc "Principal account that custodies TOKEN-ID on marmalade-v2.ledger while listed."
    (create-principal (escrow-guard token-id)))

  (defun create-collection:string
    ( name:string
      size:integer
      creator:string
      creator-guard:guard )
    @doc "Creates a Marmalade v2 collection and indexes it. Size 0 means unlimited supply."
    (enforce (> (length name) 0) "Collection name is required")
    (enforce (<= (length name) MAX-NAME-LENGTH)
      (format "Collection name has at most {} characters" [MAX-NAME-LENGTH]))
    (enforce (>= size 0) "Collection size cannot be negative")
    (enforce (validate-principal creator-guard creator)
      "Creator must match creator-guard principal")
    (let ((collection-id:string (preview-collection-id name creator-guard)))
      (marmalade-v2.collection-policy-v1.create-collection
        collection-id name size creator-guard)
      (insert collections collection-id
        { 'id: collection-id
        , 'name: name
        , 'size: size
        , 'creator: creator
        , 'minted: 0 })
      (emit-event (COLLECTION_CREATED collection-id name size creator))
      collection-id))

  (defun mint-nft:string
    ( collection-id:string
      name:string
      uri:string
      creator:string
      creator-guard:guard
      royalty-rate:decimal )
    @doc "Creates and mints a 1-of-1 Marmalade v2 NFT inside COLLECTION-ID. Pass `collection_id` in message data."
    (enforce (> (length name) 0) "NFT name is required")
    (enforce (<= (length name) MAX-NAME-LENGTH)
      (format "NFT name has at most {} characters" [MAX-NAME-LENGTH]))
    (enforce (> (length uri) 0) "NFT URI is required")
    (enforce (<= (length uri) MAX-URI-LENGTH)
      (format "NFT URI has at most {} characters" [MAX-URI-LENGTH]))
    (enforce (validate-principal creator-guard creator)
      "Creator must match creator-guard principal")
    (enforce (and (>= royalty-rate 0.0) (<= royalty-rate MAX-ROYALTY-RATE))
      (format "Royalty rate must be between 0.0 and {}" [MAX-ROYALTY-RATE]))
    (enforce (= (read-string "collection_id") collection-id)
      "Message data collection_id must match collection-id argument")
    (with-read collections collection-id
      { 'minted := minted
      , 'size := max-size }
      (enforce (or (= max-size 0) (< minted max-size))
        "Collection has reached its maximum size")
      (let* ( (policies:[module{kip.token-policy-v2}] (nft-policies))
              (token-id:string (preview-token-id uri creator-guard)) )
        (marmalade-v2.ledger.create-token token-id 0 uri policies creator-guard)
        (marmalade-v2.ledger.mint token-id creator creator-guard 1.0)
        (insert nfts token-id
          { 'token-id: token-id
          , 'collection-id: collection-id
          , 'name: name
          , 'uri: uri
          , 'creator: creator
          , 'owner: creator
          , 'owner-guard: creator-guard
          , 'royalty-rate: royalty-rate
          , 'listed-price: 0.0
          , 'listed: false })
        (update collections collection-id { 'minted: (+ minted 1) })
        (emit-event (NFT_MINTED token-id collection-id name creator royalty-rate))
        token-id)))

  (defun list-nft:string
    ( token-id:string
      seller:string
      price:decimal )
    @doc "Escrows TOKEN-ID on marmalade-v2.ledger and lists it for fixed-price KDA sale."
    (enforce (> price 0.0) "Listing price must be positive")
    (coin.enforce-unit price)
    (with-read nfts token-id
      { 'owner := owner
      , 'listed := listed }
      (enforce (not listed) "NFT is already listed")
      (enforce (= owner seller) "Only the current owner can list this NFT")
      (enforce (= 1.0 (marmalade-v2.ledger.get-balance token-id seller))
        "Seller does not hold token on marmalade-v2.ledger")
      (let ( (escrow:string (escrow-account token-id))
             (eguard:guard (escrow-guard token-id)) )
        (marmalade-v2.ledger.transfer-create token-id seller escrow eguard 1.0)
        (update nfts token-id
          { 'listed: true
          , 'listed-price: price })
        (emit-event (NFT_LISTED token-id seller price))
        token-id)))

  (defun cancel-listing:string
    ( token-id:string
      seller:string )
    @doc "Cancels an active listing and returns TOKEN-ID from marketplace escrow to SELLER."
    (with-read nfts token-id
      { 'owner := owner
      , 'owner-guard := owner-guard
      , 'listed := listed }
      (enforce listed "NFT is not listed")
      (enforce (= owner seller) "Only the listing seller can cancel")
      (with-capability (SELLER token-id seller)
        (let ((escrow:string (escrow-account token-id)))
          (with-capability (MARKET_ESCROW token-id)
            (install-capability (marmalade-v2.ledger.TRANSFER token-id escrow seller 1.0))
            (marmalade-v2.ledger.transfer-create token-id escrow seller owner-guard 1.0)))
        (update nfts token-id
          { 'listed: false
          , 'listed-price: 0.0 })
        (emit-event (LISTING_CANCELLED token-id seller))
        token-id)))

  (defun quote-buy:object{buy-quote} (token-id:string buyer:string)
    @doc "Computes exact KDA seller payout and creator royalty for buying TOKEN-ID."
    (with-read nfts token-id
      { 'owner := seller
      , 'creator := creator
      , 'listed := listed
      , 'listed-price := price
      , 'royalty-rate := royalty-rate }
      (enforce listed "NFT is not listed for sale")
      (let* ( (royalty:decimal
                (if (and (!= creator seller) (!= creator buyer))
                  (floor (* price royalty-rate) (coin.precision))
                  0.0))
              (seller-payout:decimal (- price royalty)) )
        { 'token-id: token-id
        , 'seller: seller
        , 'creator: creator
        , 'price: price
        , 'royalty: royalty
        , 'seller-payout: seller-payout })))

  (defun buy-nft:string
    ( token-id:string
      buyer:string
      buyer-guard:guard )
    @doc "Atomically swaps KDA (paying creator royalty on secondary sales) for the escrowed Marmalade v2 NFT."
    (enforce (validate-principal buyer-guard buyer)
      "Buyer must match buyer-guard principal")
    (let ((q:object{buy-quote} (quote-buy token-id buyer)))
      (bind q
        { 'seller := seller
        , 'creator := creator
        , 'price := price
        , 'royalty := royalty
        , 'seller-payout := seller-payout }
        (enforce (!= buyer seller) "Seller cannot buy their own listing")
        (if (> royalty 0.0)
          (coin.transfer buyer creator royalty)
          "No royalty")
        (coin.transfer buyer seller seller-payout)
        (let ((escrow:string (escrow-account token-id)))
          (with-capability (MARKET_ESCROW token-id)
            (install-capability (marmalade-v2.ledger.TRANSFER token-id escrow buyer 1.0))
            (marmalade-v2.ledger.transfer-create token-id escrow buyer buyer-guard 1.0)))
        (update nfts token-id
          { 'owner: buyer
          , 'owner-guard: buyer-guard
          , 'listed: false
          , 'listed-price: 0.0 })
        (emit-event (NFT_SOLD token-id seller buyer price royalty))
        token-id)))

  (defun transfer-nft:string
    ( token-id:string
      from:string
      to:string
      to-guard:guard )
    @doc "Transfers TOKEN-ID directly on marmalade-v2.ledger and updates the marketplace index."
    (enforce (!= from to) "Cannot transfer NFT to yourself")
    (enforce (validate-principal to-guard to)
      "Recipient must match to-guard principal")
    (with-read nfts token-id
      { 'owner := owner
      , 'listed := listed }
      (enforce (not listed) "Cancel the active listing before transferring")
      (enforce (= owner from) "Only the current owner can transfer this NFT")
      (marmalade-v2.ledger.transfer-create token-id from to to-guard 1.0)
      (update nfts token-id
        { 'owner: to
        , 'owner-guard: to-guard })
      (emit-event (NFT_TRANSFERRED token-id from to))
      token-id))

  (defun get-collections:[object{collection-record}] ()
    @doc "Lists all indexed collections. Run via /local."
    (select collections (constantly true)))

  (defun get-collection:object{collection-record} (collection-id:string)
    @doc "Reads a single collection record by id."
    (read collections collection-id))

  (defun get-nfts:[object{nft-record}] ()
    @doc "Lists all indexed NFTs. Run via /local."
    (select nfts (constantly true)))

  (defun get-nft:object{nft-record} (token-id:string)
    @doc "Reads a single indexed NFT record by token id."
    (read nfts token-id))

  (defun owner-of:string (token-id:string)
    @doc "Returns the indexed owner (or listing seller while escrowed) of TOKEN-ID."
    (at 'owner (read nfts token-id)))
)

(if (read-msg "upgrade")
  "Upgraded {{name}}"
  [ (create-table collections)
    (create-table nfts) ])
