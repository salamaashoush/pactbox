//! Standard Ethereum JSON-RPC 2.0 subset over [`SimEvmChain`] for `pact devnet`
//! and the browser playground (`viem` / EIP-1193).

use alloy_consensus::{Transaction as _, TxReceipt as _};
use alloy_eips::eip2718::Typed2718;
use alloy_primitives::{Address, B256, Bytes, TxKind, U256};
use pactbox_crypto::{decode_base16, encode_base16};
use serde_json::{Value, json};

use super::chain::{SimBlock, SimEvmChain, SimTxRecord};

impl SimEvmChain {
  /// Handles a JSON-RPC 2.0 request (single object or batch array) and returns
  /// the serialized JSON response.
  #[must_use]
  pub fn rpc(&mut self, request_json: &str) -> String {
    let parsed: Value = match serde_json::from_str(request_json) {
      Ok(v) => v,
      Err(e) => {
        return rpc_err(&Value::Null, -32700, &format!("parse error: {e}")).to_string();
      },
    };
    let response = match parsed {
      Value::Array(batch) => {
        let items: Vec<Value> = batch.iter().map(|req| self.rpc_value(req)).collect();
        Value::Array(items)
      },
      other => self.rpc_value(&other),
    };
    response.to_string()
  }

  /// Handles one decoded JSON-RPC 2.0 request object.
  #[must_use]
  pub fn rpc_value(&mut self, req: &Value) -> Value {
    let id = req.get("id").cloned().unwrap_or(Value::Null);
    let Some(method) = req.get("method").and_then(Value::as_str) else {
      return rpc_err(&id, -32600, "invalid request: missing method");
    };
    let params = req
      .get("params")
      .and_then(Value::as_array)
      .map_or(&[][..], Vec::as_slice);
    match self.dispatch_rpc(method, params) {
      Ok(result) => json!({ "jsonrpc": "2.0", "id": id, "result": result }),
      Err((code, msg)) => rpc_err(&id, code, &msg),
    }
  }

  fn dispatch_rpc(&mut self, method: &str, params: &[Value]) -> Result<Value, (i64, String)> {
    match method {
      "eth_chainId" => Ok(json!(hex_u64(self.eth_chain_id()))),
      "net_version" => Ok(json!(self.eth_chain_id().to_string())),
      "web3_clientVersion" => Ok(json!("pactbox-chainweb-evm-sim/0.1.0")),
      "eth_blockNumber" => Ok(json!(hex_u64(self.head().header.number))),
      "eth_gasPrice" => Ok(json!(hex_u64(self.next_base_fee().saturating_add(1_000_000_000)))),
      "eth_maxPriorityFeePerGas" => Ok(json!(hex_u64(1_000_000_000))),
      "eth_getBalance" => self.rpc_get_balance(params),
      "eth_getTransactionCount" => self.rpc_get_tx_count(params),
      "eth_getCode" => self.rpc_get_code(params),
      "eth_getStorageAt" => self.rpc_get_storage_at(params),
      "eth_call" => self.rpc_call(params),
      "eth_estimateGas" => self.rpc_estimate_gas(params),
      "eth_feeHistory" => self.rpc_fee_history(params),
      "eth_sendRawTransaction" => self.rpc_send_raw_tx(params),
      "eth_getTransactionByHash" => self.rpc_get_tx_by_hash(params),
      "eth_getTransactionReceipt" => self.rpc_get_receipt(params),
      "eth_getLogs" => self.rpc_get_logs(params),
      "eth_getBlockByNumber" => self.rpc_get_block_by_number(params),
      "eth_getBlockByHash" => self.rpc_get_block_by_hash(params),
      _ => Err((-32601, format!("method not found: {method}"))),
    }
  }

  fn rpc_get_balance(&self, params: &[Value]) -> Result<Value, (i64, String)> {
    let addr = parse_address(params.first())?;
    let bal = self.state().account(&addr).map_or(U256::ZERO, |a| a.balance);
    Ok(json!(hex_u256(bal)))
  }

  fn rpc_get_tx_count(&self, params: &[Value]) -> Result<Value, (i64, String)> {
    let addr = parse_address(params.first())?;
    let tag = params.get(1).and_then(Value::as_str).unwrap_or("latest");
    let nonce = if tag == "pending" {
      self.pending_nonce(&addr)
    } else {
      self.state().account(&addr).map_or(0, |a| a.nonce)
    };
    Ok(json!(hex_u64(nonce)))
  }

  fn rpc_get_code(&self, params: &[Value]) -> Result<Value, (i64, String)> {
    let addr = parse_address(params.first())?;
    Ok(json!(hex_bytes(&self.state().code(&addr))))
  }

  fn rpc_get_storage_at(&self, params: &[Value]) -> Result<Value, (i64, String)> {
    let addr = parse_address(params.first())?;
    let slot = parse_u256(params.get(1))?;
    let val = self.state().storage_slot(&addr, slot);
    Ok(json!(format!("0x{:064x}", val)))
  }

  fn rpc_call(&self, params: &[Value]) -> Result<Value, (i64, String)> {
    let call = parse_call_obj(params.first())?;
    let out = self
      .call(call.from, call.to, call.gas, call.gas_price, call.value, call.input)
      .map_err(|e| (-32000, e))?;
    if !out.success {
      return Err((3, out.reason.unwrap_or_else(|| "execution reverted".to_owned())));
    }
    Ok(json!(hex_bytes(&out.output)))
  }

  fn rpc_estimate_gas(&self, params: &[Value]) -> Result<Value, (i64, String)> {
    let call = parse_call_obj(params.first())?;
    let gas = self
      .estimate_gas(call.from, call.to, call.gas, call.gas_price, call.value, &call.input)
      .map_err(|e| (-32000, e))?;
    Ok(json!(hex_u64(gas)))
  }

  fn rpc_fee_history(&self, params: &[Value]) -> Result<Value, (i64, String)> {
    let count = parse_u64_param(params.first())?.min(1024);
    let newest = self.resolve_block_tag(params.get(1))?;
    let percentiles_len = params.get(2).and_then(Value::as_array).map_or(0, Vec::len);
    let oldest = newest.saturating_add(1).saturating_sub(count);
    let mut base_fees = Vec::new();
    let mut gas_ratios = Vec::new();
    let mut rewards = Vec::new();
    for h in oldest..=newest {
      if let Some(b) = self.block(h) {
        base_fees.push(json!(hex_u64(b.header.base_fee_per_gas)));
        let ratio = if b.header.gas_limit == 0 {
          Value::Number(serde_json::Number::from(0))
        } else {
          let scaled = u128::from(b.header.gas_used).saturating_mul(1_000_000) / u128::from(b.header.gas_limit);
          let text = format!("{}.{:06}", scaled / 1_000_000, scaled % 1_000_000);
          serde_json::from_str::<Value>(&text).unwrap_or_else(|_| Value::Number(serde_json::Number::from(0)))
        };
        gas_ratios.push(ratio);
        if percentiles_len > 0 {
          let row: Vec<Value> = (0..percentiles_len).map(|_| json!("0x3b9aca00")).collect();
          rewards.push(Value::Array(row));
        }
      }
    }
    base_fees.push(json!(hex_u64(self.next_base_fee())));
    let mut obj = json!({
      "oldestBlock": hex_u64(oldest),
      "baseFeePerGas": base_fees,
      "gasUsedRatio": gas_ratios,
    });
    if percentiles_len > 0 {
      obj["reward"] = Value::Array(rewards);
    }
    Ok(obj)
  }

  fn rpc_send_raw_tx(&mut self, params: &[Value]) -> Result<Value, (i64, String)> {
    let raw = parse_hex_bytes(params.first())?;
    let hash = self.send_raw_transaction(&raw).map_err(|e| (-32000, e))?;
    Ok(json!(format!("{hash:#x}")))
  }

  fn rpc_get_tx_by_hash(&self, params: &[Value]) -> Result<Value, (i64, String)> {
    let hash = parse_b256(params.first())?;
    Ok(self.transaction_by_hash(&hash).map_or(Value::Null, format_tx))
  }

  fn rpc_get_receipt(&self, params: &[Value]) -> Result<Value, (i64, String)> {
    let hash = parse_b256(params.first())?;
    Ok(self.transaction_by_hash(&hash).map_or(Value::Null, format_receipt))
  }

  fn rpc_get_logs(&self, params: &[Value]) -> Result<Value, (i64, String)> {
    let filter = params
      .first()
      .and_then(Value::as_object)
      .ok_or((-32602, "expected log filter object".to_owned()))?;
    let (from_block, to_block) = if let Some(bh) = filter.get("blockHash") {
      let hash = parse_b256(Some(bh))?;
      let Some(b) = self.block_by_hash(&hash) else {
        return Ok(Value::Array(Vec::new()));
      };
      (b.header.number, b.header.number)
    } else {
      let from = self.resolve_block_tag(filter.get("fromBlock"))?;
      let to = self.resolve_block_tag(filter.get("toBlock"))?;
      (from, to)
    };
    let addresses = parse_address_filter(filter.get("address"))?;
    let topics = parse_topics_filter(filter.get("topics"))?;
    let mut out = Vec::new();
    for h in from_block..=to_block {
      let Some(block) = self.block(h) else {
        continue;
      };
      let mut log_idx = 0u64;
      for tx in &block.txs {
        for log in tx.receipt.logs() {
          let matches_addr = addresses.is_empty() || addresses.contains(&log.address);
          let matches_topics = topics
            .iter()
            .enumerate()
            .all(|(i, allowed)| allowed.is_empty() || log.topics().get(i).is_some_and(|t| allowed.contains(t)));
          if matches_addr && matches_topics {
            out.push(format_log(tx, log, log_idx));
          }
          log_idx += 1;
        }
      }
    }
    Ok(Value::Array(out))
  }

  fn rpc_get_block_by_number(&self, params: &[Value]) -> Result<Value, (i64, String)> {
    let num = self.resolve_block_tag(params.first())?;
    let full = params.get(1).and_then(Value::as_bool).unwrap_or(false);
    Ok(self.block(num).map_or(Value::Null, |b| format_block(b, full)))
  }

  fn rpc_get_block_by_hash(&self, params: &[Value]) -> Result<Value, (i64, String)> {
    let hash = parse_b256(params.first())?;
    let full = params.get(1).and_then(Value::as_bool).unwrap_or(false);
    Ok(self.block_by_hash(&hash).map_or(Value::Null, |b| format_block(b, full)))
  }

  fn resolve_block_tag(&self, val: Option<&Value>) -> Result<u64, (i64, String)> {
    let Some(s) = val.and_then(Value::as_str) else {
      return Ok(self.head().header.number);
    };
    match s {
      "latest" | "pending" | "safe" | "finalized" => Ok(self.head().header.number),
      "earliest" => Ok(0),
      hex => parse_hex_u64(hex),
    }
  }
}

struct CallParams {
  from: Address,
  to: Option<Address>,
  gas: Option<u64>,
  gas_price: Option<u128>,
  value: U256,
  input: Bytes,
}

fn parse_call_obj(val: Option<&Value>) -> Result<CallParams, (i64, String)> {
  let obj = val
    .and_then(Value::as_object)
    .ok_or((-32602, "expected call object".to_owned()))?;
  let from = match obj.get("from") {
    Some(v) if !v.is_null() => parse_address(Some(v))?,
    _ => Address::ZERO,
  };
  let to = match obj.get("to") {
    Some(v) if !v.is_null() => Some(parse_address(Some(v))?),
    _ => None,
  };
  let gas = match obj.get("gas") {
    Some(v) if !v.is_null() => Some(parse_u64_param(Some(v))?),
    _ => None,
  };
  let gas_price = match obj.get("gasPrice").or_else(|| obj.get("maxFeePerGas")) {
    Some(v) if !v.is_null() => Some(u128::try_from(parse_u256(Some(v))?).unwrap_or(u128::MAX)),
    _ => None,
  };
  let value = match obj.get("value") {
    Some(v) if !v.is_null() => parse_u256(Some(v))?,
    _ => U256::ZERO,
  };
  let input = match obj.get("input").or_else(|| obj.get("data")) {
    Some(v) if !v.is_null() => Bytes::from(parse_hex_bytes(Some(v))?),
    _ => Bytes::new(),
  };
  Ok(CallParams {
    from,
    to,
    gas,
    gas_price,
    value,
    input,
  })
}

fn format_block(block: &SimBlock, full: bool) -> Value {
  let h = &block.header;
  let txs: Vec<Value> = if full {
    block.txs.iter().map(format_tx).collect()
  } else {
    block.txs.iter().map(|t| json!(format!("{:#x}", t.hash))).collect()
  };
  let withdrawals: Vec<Value> = block
    .payload
    .data
    .as_ref()
    .map(|d| {
      d.withdrawals
        .iter()
        .map(|w| {
          json!({
            "index": hex_u64(w.index),
            "validatorIndex": hex_u64(w.validator_index),
            "address": format!("{:#x}", w.address),
            "amount": hex_u64(w.amount),
          })
        })
        .collect()
    })
    .unwrap_or_default();
  json!({
    "parentHash": format!("{:#x}", h.parent_hash),
    "sha3Uncles": format!("{:#x}", h.ommers_hash),
    "miner": format!("{:#x}", h.beneficiary),
    "stateRoot": format!("{:#x}", h.state_root),
    "transactionsRoot": format!("{:#x}", h.transactions_root),
    "receiptsRoot": format!("{:#x}", h.receipts_root),
    "logsBloom": format!("{:#x}", h.logs_bloom),
    "difficulty": hex_u256(h.difficulty),
    "number": hex_u64(h.number),
    "gasLimit": hex_u64(h.gas_limit),
    "gasUsed": hex_u64(h.gas_used),
    "timestamp": hex_u64(h.timestamp),
    "extraData": hex_bytes(&h.extra_data),
    "mixHash": format!("{:#x}", h.mix_hash),
    "nonce": format!("{:#x}", h.nonce),
    "baseFeePerGas": hex_u64(h.base_fee_per_gas),
    "withdrawalsRoot": format!("{:#x}", h.withdrawals_root),
    "blobGasUsed": hex_u64(h.blob_gas_used),
    "excessBlobGas": hex_u64(h.excess_blob_gas),
    "parentBeaconBlockRoot": format!("{:#x}", h.parent_beacon_block_root),
    "requestsHash": format!("{:#x}", h.requests_hash),
    "hash": format!("{:#x}", block.block_hash),
    "size": hex_u64(u64::try_from(block.rlp.len()).unwrap_or(u64::MAX)),
    "transactions": txs,
    "withdrawals": withdrawals,
    "uncles": [],
  })
}

fn format_tx(tx: &SimTxRecord) -> Value {
  let to = match tx.envelope.kind() {
    TxKind::Call(addr) => json!(format!("{addr:#x}")),
    TxKind::Create => Value::Null,
  };
  let mut obj = json!({
    "blockHash": format!("{:#x}", tx.block_hash),
    "blockNumber": hex_u64(tx.block_number),
    "from": format!("{:#x}", tx.sender),
    "gas": hex_u64(tx.envelope.gas_limit()),
    "gasPrice": hex_u128(tx.effective_gas_price),
    "hash": format!("{:#x}", tx.hash),
    "input": hex_bytes(tx.envelope.input()),
    "nonce": hex_u64(tx.envelope.nonce()),
    "to": to,
    "transactionIndex": hex_u64(u64::try_from(tx.tx_index).unwrap_or(u64::MAX)),
    "value": hex_u256(tx.envelope.value()),
    "type": hex_u64(u64::from(tx.envelope.ty())),
  });
  if let Some(cid) = tx.envelope.chain_id() {
    obj["chainId"] = json!(hex_u64(cid));
  }
  if let Some(tip) = tx.envelope.max_priority_fee_per_gas() {
    obj["maxPriorityFeePerGas"] = json!(hex_u128(tip));
    obj["maxFeePerGas"] = json!(hex_u128(tx.envelope.max_fee_per_gas()));
  }
  obj
}

fn format_receipt(tx: &SimTxRecord) -> Value {
  let logs: Vec<Value> = tx
    .receipt
    .logs()
    .iter()
    .enumerate()
    .map(|(i, l)| format_log(tx, l, u64::try_from(i).unwrap_or(u64::MAX)))
    .collect();
  let to = match tx.envelope.kind() {
    TxKind::Call(addr) => json!(format!("{addr:#x}")),
    TxKind::Create => Value::Null,
  };
  let contract = tx.contract_address.map_or(Value::Null, |a| json!(format!("{a:#x}")));
  json!({
    "blockHash": format!("{:#x}", tx.block_hash),
    "blockNumber": hex_u64(tx.block_number),
    "contractAddress": contract,
    "cumulativeGasUsed": hex_u64(tx.receipt.cumulative_gas_used()),
    "effectiveGasPrice": hex_u128(tx.effective_gas_price),
    "from": format!("{:#x}", tx.sender),
    "gasUsed": hex_u64(tx.gas_used),
    "logs": logs,
    "logsBloom": format!("{:#x}", tx.receipt.bloom()),
    "status": if tx.receipt.status() { "0x1" } else { "0x0" },
    "to": to,
    "transactionHash": format!("{:#x}", tx.hash),
    "transactionIndex": hex_u64(u64::try_from(tx.tx_index).unwrap_or(u64::MAX)),
    "type": hex_u64(u64::from(tx.envelope.ty())),
  })
}

fn format_log(tx: &SimTxRecord, log: &alloy_primitives::Log, log_index: u64) -> Value {
  let topics: Vec<Value> = log.topics().iter().map(|t| json!(format!("{t:#x}"))).collect();
  json!({
    "address": format!("{:#x}", log.address),
    "topics": topics,
    "data": hex_bytes(&log.data.data),
    "blockNumber": hex_u64(tx.block_number),
    "transactionHash": format!("{:#x}", tx.hash),
    "transactionIndex": hex_u64(u64::try_from(tx.tx_index).unwrap_or(u64::MAX)),
    "blockHash": format!("{:#x}", tx.block_hash),
    "logIndex": hex_u64(log_index),
    "removed": false,
  })
}

fn rpc_err(id: &Value, code: i64, message: &str) -> Value {
  json!({
    "jsonrpc": "2.0",
    "id": id,
    "error": { "code": code, "message": message },
  })
}

fn hex_u64(n: u64) -> String {
  format!("0x{n:x}")
}

fn hex_u128(n: u128) -> String {
  format!("0x{n:x}")
}

fn hex_u256(n: U256) -> String {
  format!("0x{n:x}")
}

fn hex_bytes(bytes: &[u8]) -> String {
  format!("0x{}", encode_base16(bytes))
}

fn strip_0x(s: &str) -> &str {
  s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")).unwrap_or(s)
}

fn parse_hex_u64(s: &str) -> Result<u64, (i64, String)> {
  u64::from_str_radix(strip_0x(s), 16).map_err(|_| (-32602, format!("invalid hex quantity: {s}")))
}

fn parse_u64_param(val: Option<&Value>) -> Result<u64, (i64, String)> {
  match val {
    Some(Value::String(s)) => parse_hex_u64(s),
    Some(Value::Number(n)) => n.as_u64().ok_or((-32602, format!("invalid integer quantity: {n}"))),
    _ => Err((-32602, "missing quantity parameter".to_owned())),
  }
}

fn parse_u256(val: Option<&Value>) -> Result<U256, (i64, String)> {
  let Some(s) = val.and_then(Value::as_str) else {
    return Err((-32602, "expected hex quantity string".to_owned()));
  };
  U256::from_str_radix(strip_0x(s), 16).map_err(|_| (-32602, format!("invalid hex U256: {s}")))
}

fn parse_address(val: Option<&Value>) -> Result<Address, (i64, String)> {
  let Some(s) = val.and_then(Value::as_str) else {
    return Err((-32602, "expected hex address string".to_owned()));
  };
  s.parse::<Address>()
    .map_err(|_| (-32602, format!("invalid address: {s}")))
}

fn parse_b256(val: Option<&Value>) -> Result<B256, (i64, String)> {
  let Some(s) = val.and_then(Value::as_str) else {
    return Err((-32602, "expected 32-byte hex hash".to_owned()));
  };
  s.parse::<B256>()
    .map_err(|_| (-32602, format!("invalid 32-byte hash: {s}")))
}

fn parse_hex_bytes(val: Option<&Value>) -> Result<Vec<u8>, (i64, String)> {
  let Some(s) = val.and_then(Value::as_str) else {
    return Err((-32602, "expected hex data string".to_owned()));
  };
  let hex = strip_0x(s);
  if hex.is_empty() {
    return Ok(Vec::new());
  }
  decode_base16(hex.as_bytes()).map_err(|e| (-32602, format!("invalid hex bytes: {e}")))
}

fn parse_address_filter(val: Option<&Value>) -> Result<Vec<Address>, (i64, String)> {
  match val {
    None | Some(Value::Null) => Ok(Vec::new()),
    Some(Value::String(_)) => Ok(vec![parse_address(val)?]),
    Some(Value::Array(arr)) => arr.iter().map(|v| parse_address(Some(v))).collect(),
    _ => Err((-32602, "invalid address filter".to_owned())),
  }
}

fn parse_topics_filter(val: Option<&Value>) -> Result<Vec<Vec<B256>>, (i64, String)> {
  let Some(arr) = val.and_then(Value::as_array) else {
    return Ok(Vec::new());
  };
  let mut out = Vec::with_capacity(arr.len());
  for item in arr {
    match item {
      Value::Null => out.push(Vec::new()),
      Value::String(_) => out.push(vec![parse_b256(Some(item))?]),
      Value::Array(alts) => {
        let mut set = Vec::with_capacity(alts.len());
        for a in alts {
          set.push(parse_b256(Some(a))?);
        }
        out.push(set);
      },
      _ => return Err((-32602, "invalid topics filter".to_owned())),
    }
  }
  Ok(out)
}
