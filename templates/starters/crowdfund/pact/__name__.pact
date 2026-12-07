(namespace "{{namespace}}")

(module {{name}} GOVERNANCE
  @doc "Time-locked crowdfunding vault holding real KDA in a module capability-guarded coin account. Creators claim raised KDA once the goal is met; backers reclaim full refunds if the deadline passes without reaching the goal."

  (defcap GOVERNANCE ()
    @doc "Upgrading the module requires the project's admin keyset."
    (enforce-keyset "{{namespace}}.admin"))

  (defconst MAX_ID_LENGTH:integer 64
    @doc "Maximum length of a campaign id, in characters.")

  (defconst MAX_TITLE_LENGTH:integer 100
    @doc "Maximum length of a campaign title, in characters.")

  (defconst MAX_DESCRIPTION_LENGTH:integer 400
    @doc "Maximum length of a campaign description, in characters.")

  (defschema campaign
    @doc "A crowdfunding campaign with a KDA funding goal and deadline."
    id:string
    title:string
    description:string
    creator:string
    creator-guard:guard
    goal:decimal
    raised:decimal
    deadline:time
    claimed:bool
    backer-count:integer)

  (defschema pledge-record
    @doc "A backer's cumulative KDA pledge toward a specific campaign."
    campaign-id:string
    backer:string
    backer-guard:guard
    amount:decimal
    refunded:bool)

  (deftable campaigns:{campaign})
  (deftable pledges:{pledge-record})

  (defcap VAULT ()
    @doc "Internal capability guarding the module's coin vault account."
    true)

  (defcap CREATOR_AUTH:bool (campaign-id:string)
    @doc "Authorizes the creator of CAMPAIGN-ID to create or claim it."
    (enforce-guard (at 'creator-guard (read campaigns campaign-id))))

  (defcap BACKER_AUTH:bool (campaign-id:string backer:string)
    @doc "Authorizes BACKER to refund their pledge from an underfunded expired campaign."
    (enforce-guard (at 'backer-guard (read pledges (pledge-key campaign-id backer)))))

  (defcap CAMPAIGN_CREATED:bool
    (id:string creator:string title:string goal:decimal deadline:time)
    @doc "Emitted when a new crowdfunding campaign is launched."
    @event
    true)

  (defcap PLEDGED:bool
    (campaign-id:string backer:string amount:decimal total-raised:decimal)
    @doc "Emitted when a backer pledges KDA to a campaign."
    @event
    true)

  (defcap CLAIMED:bool
    (campaign-id:string creator:string amount:decimal)
    @doc "Emitted when a creator claims funds from a funded campaign."
    @event
    true)

  (defcap REFUNDED:bool
    (campaign-id:string backer:string amount:decimal)
    @doc "Emitted when a backer reclaims their pledge after an underfunded deadline."
    @event
    true)

  (defun vault-guard:guard ()
    @doc "Capability guard controlling the crowdfunding KDA vault in coin."
    (create-capability-guard (VAULT)))

  (defun vault-account:string ()
    @doc "Principal account in coin that holds all active campaign pledges."
    (create-principal (vault-guard)))

  (defun pledge-key:string (campaign-id:string backer:string)
    @doc "Composite table key for a backer's pledge to a campaign."
    (format "{}:{}" [campaign-id backer]))

  (defun create-campaign:string
    ( id:string
      title:string
      description:string
      creator:string
      creator-guard:guard
      goal:decimal
      deadline:time )
    @doc "Creates a new crowdfunding campaign ID with KDA GOAL and DEADLINE."
    (enforce (> (length id) 0) "Campaign id is required")
    (enforce (<= (length id) MAX_ID_LENGTH)
      (format "Campaign id has at most {} characters" [MAX_ID_LENGTH]))
    (enforce (not (contains ":" id)) "Campaign id cannot contain ':'")
    (enforce (> (length title) 0) "Campaign title is required")
    (enforce (<= (length title) MAX_TITLE_LENGTH)
      (format "Campaign title has at most {} characters" [MAX_TITLE_LENGTH]))
    (enforce (<= (length description) MAX_DESCRIPTION_LENGTH)
      (format "Campaign description has at most {} characters" [MAX_DESCRIPTION_LENGTH]))
    (enforce (validate-principal creator-guard creator)
      "Creator account must match creator-guard principal")
    (enforce (> goal 0.0) "Funding goal must be positive")
    (enforce (> deadline (at 'block-time (chain-data)))
      "Deadline must be in the future")
    (with-default-read campaigns id
      { 'id: "" }
      { 'id := existing }
      (enforce (= existing "") (format "Campaign {} already exists" [id])))
    (insert campaigns id
      { 'id: id
      , 'title: title
      , 'description: description
      , 'creator: creator
      , 'creator-guard: creator-guard
      , 'goal: goal
      , 'raised: 0.0
      , 'deadline: deadline
      , 'claimed: false
      , 'backer-count: 0 })
    (with-capability (CREATOR_AUTH id)
      (emit-event (CAMPAIGN_CREATED id creator title goal deadline)))
    id)

  (defun pledge:decimal
    ( campaign-id:string
      backer:string
      backer-guard:guard
      amount:decimal )
    @doc "Transfers AMOUNT KDA from BACKER into the module vault toward CAMPAIGN-ID. Returns backer's cumulative pledge."
    (enforce (> amount 0.0) "Pledge amount must be positive")
    (enforce (validate-principal backer-guard backer)
      "Backer account must match backer-guard principal")
    (with-read campaigns campaign-id
      { 'raised := raised
      , 'deadline := deadline
      , 'claimed := claimed
      , 'backer-count := backer-count }
      (enforce (not claimed) "Campaign has already been claimed")
      (enforce (< (at 'block-time (chain-data)) deadline)
        "Campaign deadline has passed")
      (coin.transfer-create backer (vault-account) (vault-guard) amount)
      (let ((key (pledge-key campaign-id backer)))
        (with-default-read pledges key
          { 'amount: 0.0, 'refunded: false }
          { 'amount := prev-amount, 'refunded := prev-refunded }
          (enforce (not prev-refunded) "Pledge was already refunded")
          (let ((new-pledge (+ prev-amount amount))
                (new-raised (+ raised amount))
                (new-count (if (= prev-amount 0.0) (+ backer-count 1) backer-count)))
            (write pledges key
              { 'campaign-id: campaign-id
              , 'backer: backer
              , 'backer-guard: backer-guard
              , 'amount: new-pledge
              , 'refunded: false })
            (update campaigns campaign-id
              { 'raised: new-raised
              , 'backer-count: new-count })
            (emit-event (PLEDGED campaign-id backer amount new-raised))
            new-pledge)))))

  (defun claim:decimal (campaign-id:string)
    @doc "Allows the campaign creator to claim all raised KDA once the goal is reached."
    (with-read campaigns campaign-id
      { 'creator := creator
      , 'creator-guard := creator-guard
      , 'goal := goal
      , 'raised := raised
      , 'claimed := claimed }
      (enforce (not claimed) "Campaign has already been claimed")
      (enforce (>= raised goal) "Funding goal has not been reached")
      (with-capability (CREATOR_AUTH campaign-id)
        (update campaigns campaign-id { 'claimed: true })
        (let ((vault (vault-account)))
          (with-capability (VAULT)
            (install-capability (coin.TRANSFER vault creator raised))
            (coin.transfer-create vault creator creator-guard raised)))
        (emit-event (CLAIMED campaign-id creator raised))
        raised)))

  (defun refund:decimal (campaign-id:string backer:string)
    @doc "Allows BACKER to reclaim their pledge after DEADLINE if the campaign did not reach its goal."
    (with-read campaigns campaign-id
      { 'goal := goal
      , 'raised := raised
      , 'deadline := deadline }
      (enforce (>= (at 'block-time (chain-data)) deadline)
        "Campaign is still active")
      (enforce (< raised goal)
        "Funding goal was reached; refunds are closed"))
    (let ((key (pledge-key campaign-id backer)))
      (with-read pledges key
        { 'backer-guard := backer-guard
        , 'amount := amount
        , 'refunded := refunded }
        (enforce (not refunded) "Pledge already refunded")
        (enforce (> amount 0.0) "No pledge to refund")
        (with-capability (BACKER_AUTH campaign-id backer)
          (update pledges key { 'refunded: true })
          (let ((vault (vault-account)))
            (with-capability (VAULT)
              (install-capability (coin.TRANSFER vault backer amount))
              (coin.transfer-create vault backer backer-guard amount)))
          (emit-event (REFUNDED campaign-id backer amount))
          amount))))

  (defun get-campaign:object{campaign} (id:string)
    @doc "Reads a single campaign by id. Call via /local."
    (read campaigns id))

  (defun list-campaigns:[object{campaign}] ()
    @doc "Lists all campaigns. Call via /local."
    (select campaigns (constantly true)))

  (defun get-pledge:object{pledge-record} (campaign-id:string backer:string)
    @doc "Reads a single backer pledge for CAMPAIGN-ID. Call via /local."
    (read pledges (pledge-key campaign-id backer)))

  (defun list-pledges:[object{pledge-record}] (campaign-id:string)
    @doc "Lists all pledges for CAMPAIGN-ID. Call via /local."
    (select pledges (where 'campaign-id (= campaign-id))))

  (defun list-backer-pledges:[object{pledge-record}] (backer:string)
    @doc "Lists all pledges made by BACKER across campaigns. Call via /local."
    (select pledges (where 'backer (= backer))))
)

(if (read-msg "upgrade")
  "Upgraded {{name}}"
  [ (create-table campaigns)
    (create-table pledges) ])
