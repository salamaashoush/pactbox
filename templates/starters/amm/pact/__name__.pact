(namespace "{{namespace}}")

(module {{name}} GOVERNANCE
  @doc "Constant-product x*y=k automated market maker pairing real KDA (coin) with an integrated demo token (PUSD), 0.3% swap fee, slippage protection, and LP share accounting."

  (defcap GOVERNANCE ()
    @doc "Upgrading the module requires the project's admin keyset."
    (enforce-keyset "{{namespace}}.admin"))

  (defconst POOL-KEY:string "main"
    @doc "Singleton row key for the KDA/PUSD liquidity pool.")

  (defconst PRECISION:integer 12
    @doc "Decimal precision matching KDA's minimum unit.")

  (defconst FEE-NUMERATOR:decimal 997.0
    @doc "Swap input kept after the 0.3% liquidity-provider fee.")

  (defconst FEE-DENOMINATOR:decimal 1000.0
    @doc "Swap fee denominator.")

  (defconst MAX-FAUCET:decimal 10000.0
    @doc "Maximum demo tokens minted in a single faucet call.")

  (defconst TOKEN-SYMBOL:string "PUSD"
    @doc "Ticker symbol of the paired demo token.")

  (defschema pool
    @doc "Pool reserves, LP share supply, cumulative KDA volume, and swap count."
    reserve-kda:decimal
    reserve-token:decimal
    total-lp:decimal
    volume-kda:decimal
    swap-count:integer)

  (defschema token-account
    @doc "Paired demo token balance and guard for an account."
    balance:decimal
    guard:guard)

  (defschema lp-account
    @doc "Liquidity provider share balance and guard for an account."
    shares:decimal
    guard:guard)

  (defschema remove-result
    @doc "Amounts returned when burning LP shares."
    kda-out:decimal
    token-out:decimal)

  (deftable pools:{pool})
  (deftable token-accounts:{token-account})
  (deftable lp-accounts:{lp-account})

  (defcap POOL_VAULT:bool ()
    @doc "Internal capability protecting the pool's KDA coin account."
    true)

  (defcap USER_AUTH:bool (account:string)
    @doc "Authorizes debits of demo tokens or LP shares belonging to ACCOUNT."
    (with-default-read token-accounts account
      { 'balance: -1.0 }
      { 'balance := tok-bal }
      (if (>= tok-bal 0.0)
        (enforce-guard (at 'guard (read token-accounts account)))
        (enforce-guard (at 'guard (read lp-accounts account))))))

  (defcap FAUCET_MINTED:bool (account:string amount:decimal)
    @doc "Emitted when demo tokens are minted via the faucet."
    @event
    true)

  (defcap LIQUIDITY_ADDED:bool (provider:string kda-amount:decimal token-amount:decimal lp-minted:decimal)
    @doc "Emitted when liquidity is deposited into the pool."
    @event
    true)

  (defcap LIQUIDITY_REMOVED:bool (provider:string shares-burned:decimal kda-out:decimal token-out:decimal)
    @doc "Emitted when LP shares are burned and underlying reserves withdrawn."
    @event
    true)

  (defcap SWAPPED:bool (trader:string direction:string amount-in:decimal amount-out:decimal)
    @doc "Emitted when a swap executes against the pool."
    @event
    true)

  (defun vault-guard:guard ()
    @doc "Capability guard protecting the pool's KDA account."
    (create-capability-guard (POOL_VAULT)))

  (defun vault-account:string ()
    @doc "Deterministic coin principal holding the pool's KDA reserve."
    (create-principal (vault-guard)))

  (defun init-pool:string ()
    @doc "Initializes the singleton pool row and creates the pool's KDA coin account."
    (insert pools POOL-KEY
      { 'reserve-kda: 0.0
      , 'reserve-token: 0.0
      , 'total-lp: 0.0
      , 'volume-kda: 0.0
      , 'swap-count: 0 })
    (coin.create-account (vault-account) (vault-guard))
    "Pool initialized")

  (defun enforce-account-guard:bool (account:string guard:guard)
    @doc "Enforces that ACCOUNT is non-empty and matches GUARD when it is a principal account."
    (enforce (> (length account) 0) "Account cannot be empty")
    (if (validate-principal guard account)
      true
      (enforce (not (contains ":" account))
        (format "Account {} does not match guard" [account]))))

  (defun enforce-unit:bool (amount:decimal)
    @doc "Ensures AMOUNT has at most 12 decimal places."
    (enforce (= (floor amount PRECISION) amount)
      (format "Amount exceeds {} decimal places" [PRECISION])))

  (defun credit-token:decimal (account:string guard:guard amount:decimal)
    @doc "Internal helper crediting paired demo tokens to ACCOUNT."
    (with-default-read token-accounts account
      { 'balance: -1.0 }
      { 'balance := existing }
      (if (< existing 0.0)
        (let ((_ (insert token-accounts account { 'balance: amount, 'guard: guard })))
          amount)
        (with-read token-accounts account { 'balance := cur, 'guard := stored-guard }
          (enforce (= stored-guard guard) "Guard does not match existing token account")
          (let ((next (+ cur amount)))
            (update token-accounts account { 'balance: next })
            next)))))

  (defun debit-token:decimal (account:string amount:decimal)
    @doc "Internal helper debiting paired demo tokens from ACCOUNT."
    (require-capability (USER_AUTH account))
    (with-read token-accounts account { 'balance := cur }
      (enforce (>= cur amount) "Insufficient token balance")
      (let ((next (- cur amount)))
        (update token-accounts account { 'balance: next })
        next)))

  (defun credit-lp:decimal (account:string guard:guard shares:decimal)
    @doc "Internal helper crediting LP shares to ACCOUNT."
    (with-default-read lp-accounts account
      { 'shares: -1.0 }
      { 'shares := existing }
      (if (< existing 0.0)
        (let ((_ (insert lp-accounts account { 'shares: shares, 'guard: guard })))
          shares)
        (with-read lp-accounts account { 'shares := cur, 'guard := stored-guard }
          (enforce (= stored-guard guard) "Guard does not match existing LP account")
          (let ((next (+ cur shares)))
            (update lp-accounts account { 'shares: next })
            next)))))

  (defun faucet:decimal (account:string guard:guard amount:decimal)
    @doc "Mints demo PUSD tokens to ACCOUNT for local testing and swaps."
    (enforce-account-guard account guard)
    (enforce (> amount 0.0) "Faucet amount must be positive")
    (enforce (<= amount MAX-FAUCET)
      (format "Faucet amount cannot exceed {}" [MAX-FAUCET]))
    (enforce-unit amount)
    (let ((next (credit-token account guard amount)))
      (emit-event (FAUCET_MINTED account amount))
      next))

  (defun token-balance:decimal (account:string)
    @doc "Returns ACCOUNT's paired demo token balance, or 0.0 if absent."
    (with-default-read token-accounts account
      { 'balance: 0.0 }
      { 'balance := bal }
      bal))

  (defun lp-balance:decimal (account:string)
    @doc "Returns ACCOUNT's LP share balance, or 0.0 if absent."
    (with-default-read lp-accounts account
      { 'shares: 0.0 }
      { 'shares := shares }
      shares))

  (defun pool-stats:object{pool} ()
    @doc "Returns current pool reserves, LP supply, cumulative KDA volume, and swap count."
    (read pools POOL-KEY))

  (defun quote-kda-to-token:decimal (kda-in:decimal)
    @doc "Quotes paired demo token output for swapping KDA-IN with the 0.3% fee."
    (enforce (> kda-in 0.0) "Input amount must be positive")
    (with-read pools POOL-KEY
      { 'reserve-kda := rk
      , 'reserve-token := rt }
      (enforce (and (> rk 0.0) (> rt 0.0)) "Pool has no liquidity")
      (let* ((in-with-fee (* kda-in FEE-NUMERATOR))
             (numerator (* in-with-fee rt))
             (denominator (+ (* rk FEE-DENOMINATOR) in-with-fee)))
        (floor (/ numerator denominator) PRECISION))))

  (defun quote-token-to-kda:decimal (token-in:decimal)
    @doc "Quotes KDA output for swapping TOKEN-IN with the 0.3% fee."
    (enforce (> token-in 0.0) "Input amount must be positive")
    (with-read pools POOL-KEY
      { 'reserve-kda := rk
      , 'reserve-token := rt }
      (enforce (and (> rk 0.0) (> rt 0.0)) "Pool has no liquidity")
      (let* ((in-with-fee (* token-in FEE-NUMERATOR))
             (numerator (* in-with-fee rk))
             (denominator (+ (* rt FEE-DENOMINATOR) in-with-fee)))
        (floor (/ numerator denominator) PRECISION))))

  (defun add-liquidity:decimal
    ( provider:string
      guard:guard
      kda-amount:decimal
      token-amount:decimal )
    @doc "Deposits KDA and demo tokens into the pool and mints LP shares to PROVIDER."
    (enforce-account-guard provider guard)
    (enforce (> kda-amount 0.0) "KDA amount must be positive")
    (enforce (> token-amount 0.0) "Token amount must be positive")
    (enforce-unit kda-amount)
    (enforce-unit token-amount)
    (with-read pools POOL-KEY
      { 'reserve-kda := rk
      , 'reserve-token := rt
      , 'total-lp := total-lp }
      (let ((minted:decimal
              (if (= total-lp 0.0)
                (floor (sqrt (* kda-amount token-amount)) PRECISION)
                (let ((from-kda (floor (/ (* kda-amount total-lp) rk) PRECISION))
                      (from-tok (floor (/ (* token-amount total-lp) rt) PRECISION)))
                  (if (<= from-kda from-tok) from-kda from-tok)))))
        (enforce (> minted 0.0) "Liquidity amount too small")
        (with-capability (USER_AUTH provider)
          (debit-token provider token-amount)
          (coin.transfer provider (vault-account) kda-amount)
          (credit-lp provider guard minted)
          (update pools POOL-KEY
            { 'reserve-kda: (+ rk kda-amount)
            , 'reserve-token: (+ rt token-amount)
            , 'total-lp: (+ total-lp minted) })
          (emit-event (LIQUIDITY_ADDED provider kda-amount token-amount minted))
          minted))))

  (defun remove-liquidity:object{remove-result} (provider:string shares:decimal)
    @doc "Burns SHARES of LP tokens and returns proportional KDA and demo tokens to PROVIDER."
    (enforce (> shares 0.0) "Shares must be positive")
    (enforce-unit shares)
    (with-read lp-accounts provider
      { 'shares := user-shares
      , 'guard := lp-guard }
      (enforce (>= user-shares shares) "Insufficient LP shares")
      (with-read pools POOL-KEY
        { 'reserve-kda := rk
        , 'reserve-token := rt
        , 'total-lp := total-lp }
        (enforce (> total-lp 0.0) "Pool has no liquidity")
        (let ((kda-out (floor (/ (* shares rk) total-lp) PRECISION))
              (token-out (floor (/ (* shares rt) total-lp) PRECISION)))
          (enforce (and (> kda-out 0.0) (> token-out 0.0)) "Withdrawal amount too small")
          (with-capability (USER_AUTH provider)
            (enforce-guard lp-guard)
            (update lp-accounts provider { 'shares: (- user-shares shares) })
            (update pools POOL-KEY
              { 'reserve-kda: (- rk kda-out)
              , 'reserve-token: (- rt token-out)
              , 'total-lp: (- total-lp shares) })
            (with-capability (POOL_VAULT)
              (install-capability (coin.TRANSFER (vault-account) provider kda-out))
              (coin.transfer-create (vault-account) provider lp-guard kda-out))
            (credit-token provider lp-guard token-out)
            (emit-event (LIQUIDITY_REMOVED provider shares kda-out token-out))
            { 'kda-out: kda-out
            , 'token-out: token-out })))))

  (defun swap-kda-for-token:decimal
    ( trader:string
      guard:guard
      kda-in:decimal
      min-token-out:decimal )
    @doc "Swaps KDA-IN real KDA for paired demo tokens with slippage protection."
    (enforce-account-guard trader guard)
    (enforce (> kda-in 0.0) "Input amount must be positive")
    (enforce (>= min-token-out 0.0) "Minimum output cannot be negative")
    (enforce-unit kda-in)
    (let ((out (quote-kda-to-token kda-in)))
      (with-read pools POOL-KEY
        { 'reserve-kda := rk
        , 'reserve-token := rt
        , 'volume-kda := vol
        , 'swap-count := swaps }
        (enforce (> out 0.0) "Output amount too small")
        (enforce (>= out min-token-out)
          (format "Slippage exceeded: got {} < min {}" [out min-token-out]))
        (enforce (< out rt) "Insufficient token reserve")
        (coin.transfer trader (vault-account) kda-in)
        (credit-token trader guard out)
        (update pools POOL-KEY
          { 'reserve-kda: (+ rk kda-in)
          , 'reserve-token: (- rt out)
          , 'volume-kda: (+ vol kda-in)
          , 'swap-count: (+ swaps 1) })
        (emit-event (SWAPPED trader "KDA->TOKEN" kda-in out))
        out)))

  (defun swap-token-for-kda:decimal
    ( trader:string
      guard:guard
      token-in:decimal
      min-kda-out:decimal )
    @doc "Swaps TOKEN-IN paired demo tokens for real KDA with slippage protection."
    (enforce-account-guard trader guard)
    (enforce (> token-in 0.0) "Input amount must be positive")
    (enforce (>= min-kda-out 0.0) "Minimum output cannot be negative")
    (enforce-unit token-in)
    (let ((out (quote-token-to-kda token-in)))
      (with-read pools POOL-KEY
        { 'reserve-kda := rk
        , 'reserve-token := rt
        , 'volume-kda := vol
        , 'swap-count := swaps }
        (enforce (> out 0.0) "Output amount too small")
        (enforce (>= out min-kda-out)
          (format "Slippage exceeded: got {} < min {}" [out min-kda-out]))
        (enforce (< out rk) "Insufficient KDA reserve")
        (with-capability (USER_AUTH trader)
          (debit-token trader token-in)
          (update pools POOL-KEY
            { 'reserve-kda: (- rk out)
            , 'reserve-token: (+ rt token-in)
            , 'volume-kda: (+ vol out)
            , 'swap-count: (+ swaps 1) })
          (with-capability (POOL_VAULT)
            (install-capability (coin.TRANSFER (vault-account) trader out))
            (coin.transfer-create (vault-account) trader guard out))
          (emit-event (SWAPPED trader "TOKEN->KDA" token-in out))
          out))))
)

(if (read-msg "upgrade")
  "Upgraded {{name}}"
  [ (create-table pools)
    (create-table token-accounts)
    (create-table lp-accounts)
    (init-pool) ])
