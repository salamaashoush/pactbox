(hyperlane-message-id {"version": 3, "nonce": 1, "originDomain": 1, "sender": "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA", "destinationDomain": 626, "recipient": "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA", "messageBody": "aGVsbG8"})
----
(hyperlane-message-id {"version": 256, "nonce": 1})
----
(hyperlane-message-id {"version": 3, "nonce": 1, "originDomain": 1, "sender": "AA", "destinationDomain": 626, "recipient": "AAAA", "messageBody": ""})
----
(hyperlane-message-id {"version": 3, "nonce": 1, "originDomain": 1, "sender": "*", "destinationDomain": 626, "recipient": "AAAA", "messageBody": ""})
----
(hyperlane-message-id {"version": 3})
----
(hyperlane-encode-token-message {"recipient": (base64-encode "{\"keys\": [\"k\"], \"pred\": \"keys-all\"}"), "amount": 1.5, "chainId": "4abc"})
----
(hyperlane-encode-token-message {"recipient": "AA", "amount": 1, "chainId": "4"})
----
(hyperlane-encode-token-message {"recipient": "AA", "amount": -1.0, "chainId": "x"})
----
(hyperlane-decode-token-message (hyperlane-encode-token-message {"recipient": (base64-encode "{\"keys\": [\"k\"], \"pred\": \"keys-all\"}"), "amount": 1000000000000000000.0, "chainId": "70000"}))
----
(hyperlane-decode-token-message (hyperlane-encode-token-message {"recipient": (base64-encode "{\"keys\": [\"k\"], \"pred\": \"keys-all\"}"), "amount": 1234567.0, "chainId": "2"}))
----
(hyperlane-decode-token-message "AA")
----
(hyperlane-decode-token-message "*")
----
(hyperlane-decode-token-message (hyperlane-encode-token-message {"recipient": (base64-encode "1"), "amount": 1.0, "chainId": "2"}))
