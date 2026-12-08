//! EVM genesis chain specifications (port of `cwtools/evm-genesis/Main.hs`)
//! and the Kadena EVM precompile constants shared by the embedded reth node
//! and the in-process simulator.

use std::collections::BTreeMap;

use alloy_genesis::{ChainConfig, Genesis, GenesisAccount};
use alloy_primitives::{Address, B256, Bytes, U256, address};
use pactbox_chainweb_version::{ChainId, ChainwebVersion, ProviderKind};
use pactbox_crypto::decode_base16;

/// Address of the Kadena SHA-512/256 precompile (`0x...0420`).
pub const SHA512_256_PRECOMPILE_ADDRESS: Address = address!("0000000000000000000000000000000000000420");

/// Gas cost of the Kadena SHA-512/256 precompile: `60 + 12 * ceil(len / 32)`
/// (same formula as EIP-198 / SHA-256 precompile).
#[must_use]
pub fn sha512_256_precompile_gas(input_len: usize) -> u64 {
  let words = u64::try_from(input_len).unwrap_or(u64::MAX).div_ceil(32);
  60u64.saturating_add(12u64.saturating_mul(words))
}

/// Genesis timestamp shared by `evm-development` and `evm-testnet`:
/// `0x684c5d2a` = `2025-06-13T17:17:30Z`.
pub const EVM_GENESIS_TIMESTAMP: u64 = 0x684c_5d2a;

/// Default block gas limit on Kadena EVM chains (`0x1c9c380` = 30,000,000).
pub const EVM_GAS_LIMIT: u64 = 30_000_000;

/// Chainweb chain-id system contract: `keccak256("/Chainweb/Chain/Id/")`.
pub const CHAIN_ID_CONTRACT: Address = address!("9b02c3e2df42533e0fd166798b5a616f59dbd2cc");
const CHAIN_ID_CODE_HEX: &str = "5f545f526004601cf3";

/// EIP-4788 beacon-roots system contract.
pub const EIP4788_CONTRACT: Address = address!("000F3df6D732807Ef1319fB7B8bB8522d0Beac02");
const EIP4788_CODE_HEX: &str = "3373fffffffffffffffffffffffffffffffffffffffe14604d57602036146024575f5ffd5b5f35801560495762001fff810690815414603c575f5ffd5b62001fff01545f5260205ff35b5f5ffd5b62001fff42064281555f359062001fff015500";

/// EIP-2935 historical block hashes system contract.
pub const EIP2935_CONTRACT: Address = address!("0000F90827F1C53a10cb7A02335B175320002935");
const EIP2935_CODE_HEX: &str = "3373fffffffffffffffffffffffffffffffffffffffe14604657602036036042575f35600143038111604257611fff81430311604257611fff9006545f5260205ff35b5f5ffd5b5f35611fff60014303065500";

/// Native X-Chan redeem contract: `keccak256("/Chainweb/XChan/Redeem/")`.
pub const XCHAN_REDEEM_CONTRACT: Address = address!("49eed2ac33f09e931bd660f0168417b9614485b6");
const DEVNET_REDEEM_CODE_HEX: &str = "346101535773ad9923c37370bcbcf00ed194506d8950848956965f9060209160c060e091610140946101609061018091609a9660e3360361014c575f359860203560f01c9360223560ea1c9860263560601c9a603a3599605a359b607a359a5f60db3560c01c9a03610145576004815f80739b02c3e2df42533e0fd166798b5a616f59dbd2cc5afa1561013e5751036101375760408593602060018580896080985f869c372086528181601f8601370191013760015afa1561013057510361012957602083918193720f3df6d732807ef1319fb7b8bb8522d0beac029082525afa1561012257510361011b5781548091038411610114575f84819482948284950190555af11561010d575f80f35b600a610157565b6009610157565b6008610157565b6007610157565b6006610157565b6005610157565b6004610157565b6003610157565b6002610157565b6001610157565b5f80fd5b5f5260205ffd";
const TESTNET_REDEEM_CODE_HEX: &str = "346101535773cfc539fe84a4dd6a50070cefd638b869c745c58d5f9060209160c060e091610140946101609061018091609a9660e3360361014c575f359860203560f01c9360223560ea1c9860263560601c9a603a3599605a359b607a359a5f60db3560c01c9a03610145576004815f80739b02c3e2df42533e0fd166798b5a616f59dbd2cc5afa1561013e5751036101375760408593602060018580896080985f869c372086528181601f8601370191013760015afa1561013057510361012957602083918193720f3df6d732807ef1319fb7b8bb8522d0beac029082525afa1561012257510361011b5781548091038411610114575f84819482948284950190555af11561010d575f80f35b600a610157565b6009610157565b6008610157565b6007610157565b6006610157565b6005610157565b6004610157565b6003610157565b6002610157565b6001610157565b5f80fd5b5f5260205ffd";

/// Deterministic CREATE2 deployment proxy (`evm-development`).
pub const CREATE2_FACTORY_CONTRACT: Address = address!("4e59b44847b379578588920ca78fbf26c0b4956c");
const CREATE2_FACTORY_CODE_HEX: &str = "7fffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffe03601600081602082378035828234f58015156039578182fd5b8082525050506014600cf3";

/// 1,000,000 KDA in wei (`0xd3c21bcecceda1000000`).
const DEVNET_BALANCE: u128 = 1_000_000 * 1_000_000_000_000_000_000;

/// 5,000,000 KDA in wei (`0x422ca8b0a00a425000000`).
const TESTNET_BALANCE: u128 = 5_000_000 * 1_000_000_000_000_000_000;

const DEVNET_ACCOUNTS: [Address; 20] = [
  address!("8849BAbdDcfC1327Ad199877861B577cEBd8A7b6"),
  address!("FB8Fb7f9bdc8951040a6D195764905138F7462Ed"),
  address!("28f2d8ef4e0fe6B2E945cF5C33a0118a30a62354"),
  address!("a24a79678c9fffEF3E9A1f3cb7e51f88F173B3D5"),
  address!("47fAE86F6416e6115a80635238AFd2F18D69926B"),
  address!("87466A8266b9DFB3Dc9180a9c43946c4AB2c2cb2"),
  address!("A310Df9740eb6CC2F5E41C59C87e339142834eA4"),
  address!("D4EECE51cf451b60F59b271c5a748A8a9F16bC01"),
  address!("E08643a1C4786b573d739625FD268732dBB3d033"),
  address!("33018A42499f10B54d9dBCeBB71831C805D64cE3"),
  address!("a3659D39C901d5985450eE18a63B5b0811fDa521"),
  address!("7e99c2f1731D3750b74A2a0623C1F1DcB8cCa45e"),
  address!("Fd70Bef78778Ce8554e79D97521b69183960C574"),
  address!("EE2722c39db6014Eacc5FBe43601136825b00977"),
  address!("eDD5a9185F9F1C04a011117ad61564415057bf8F"),
  address!("99b832eb3F76ac3277b00beADC1e487C594ffb4c"),
  address!("da1380825f827C6Ea92DFB547EF0a341Cbe21d77"),
  address!("c201d4A5E6De676938533A0997802634E859e78b"),
  address!("03e95Af0fC4971EdCa12E6d2d1540c28314d15d5"),
  address!("3492DA004098d728201fD82657f1207a6E5426bd"),
];

const TESTNET_ACCOUNTS: [Address; 3] = [
  address!("9440d8ff19D278F401f49080BEfdDEFbE54F0eF2"),
  address!("E482e4F590D4155B51F4Fc21d64823f4d7854397"),
  address!("8cb33Ecc40C31B79aE414a3D958B1b094B8993ce"),
];

fn hex_bytes(s: &str) -> Bytes {
  Bytes::from(decode_base16(s.as_bytes()).unwrap_or_default())
}

fn base_genesis(eth_chain_id: u64, chain: ChainId, extra_allocs: BTreeMap<Address, GenesisAccount>) -> Genesis {
  let blob_schedule: serde_json::Value = serde_json::json!({
    "cancun": {
      "target": 0,
      "max": 0,
      "baseFeeUpdateFraction": 3_338_477
    },
    "prague": {
      "target": 0,
      "max": 0,
      "baseFeeUpdateFraction": 5_007_716
    }
  });
  let mut config = ChainConfig {
    chain_id: eth_chain_id,
    homestead_block: Some(0),
    dao_fork_block: Some(0),
    dao_fork_support: true,
    eip150_block: Some(0),
    eip155_block: Some(0),
    eip158_block: Some(0),
    byzantium_block: Some(0),
    constantinople_block: Some(0),
    petersburg_block: Some(0),
    istanbul_block: Some(0),
    muir_glacier_block: Some(0),
    berlin_block: Some(0),
    london_block: Some(0),
    arrow_glacier_block: Some(0),
    gray_glacier_block: None,
    merge_netsplit_block: Some(0),
    shanghai_time: Some(0),
    cancun_time: Some(0),
    prague_time: Some(0),
    terminal_total_difficulty: Some(U256::ZERO),
    terminal_total_difficulty_passed: true,
    ..ChainConfig::default()
  };
  config.extra_fields.insert_value("mergeForkBlock".to_owned(), 0u64).ok();
  config
    .extra_fields
    .insert_value("graphGlacierBlock".to_owned(), 0u64)
    .ok();
  config
    .extra_fields
    .insert_value("blobSchedule".to_owned(), blob_schedule)
    .ok();

  let mut alloc = extra_allocs;
  let mut cid_storage = BTreeMap::new();
  cid_storage.insert(B256::ZERO, B256::from(U256::from(chain.0)));
  alloc.insert(
    CHAIN_ID_CONTRACT,
    GenesisAccount {
      balance: U256::ZERO,
      code: Some(hex_bytes(CHAIN_ID_CODE_HEX)),
      storage: Some(cid_storage),
      ..GenesisAccount::default()
    },
  );
  alloc.insert(
    EIP4788_CONTRACT,
    GenesisAccount {
      balance: U256::ZERO,
      code: Some(hex_bytes(EIP4788_CODE_HEX)),
      ..GenesisAccount::default()
    },
  );
  alloc.insert(
    EIP2935_CONTRACT,
    GenesisAccount {
      balance: U256::ZERO,
      code: Some(hex_bytes(EIP2935_CODE_HEX)),
      ..GenesisAccount::default()
    },
  );

  Genesis {
    config,
    nonce: 0,
    timestamp: EVM_GENESIS_TIMESTAMP,
    extra_data: Bytes::new(),
    gas_limit: EVM_GAS_LIMIT,
    difficulty: U256::ZERO,
    mix_hash: B256::ZERO,
    coinbase: Address::ZERO,
    alloc,
    base_fee_per_gas: None,
    excess_blob_gas: None,
    blob_gas_used: None,
    number: Some(0),
    parent_hash: None,
    slot_number: None,
  }
}

/// Builds the Ethereum genesis specification for an EVM chain of `version`,
/// matching `cwtools/evm-genesis` (`evm-development` and `evm-testnet`).
#[must_use]
pub fn chain_spec(version: &ChainwebVersion, chain: ChainId) -> Option<Genesis> {
  let Some(ProviderKind::Evm { chain_id: eth_chain_id }) = version.provider(chain) else {
    return None;
  };
  let mut allocs = BTreeMap::new();
  match version.name.as_str() {
    "evm-development" => {
      for addr in DEVNET_ACCOUNTS {
        allocs.insert(
          addr,
          GenesisAccount {
            balance: U256::from(DEVNET_BALANCE),
            ..GenesisAccount::default()
          },
        );
      }
      allocs.insert(
        XCHAN_REDEEM_CONTRACT,
        GenesisAccount {
          balance: U256::MAX,
          code: Some(hex_bytes(DEVNET_REDEEM_CODE_HEX)),
          ..GenesisAccount::default()
        },
      );
      allocs.insert(
        CREATE2_FACTORY_CONTRACT,
        GenesisAccount {
          balance: U256::ZERO,
          code: Some(hex_bytes(CREATE2_FACTORY_CODE_HEX)),
          ..GenesisAccount::default()
        },
      );
      Some(base_genesis(eth_chain_id, chain, allocs))
    },
    "evm-testnet" => {
      for addr in TESTNET_ACCOUNTS {
        allocs.insert(
          addr,
          GenesisAccount {
            balance: U256::from(TESTNET_BALANCE),
            ..GenesisAccount::default()
          },
        );
      }
      allocs.insert(
        XCHAN_REDEEM_CONTRACT,
        GenesisAccount {
          balance: U256::MAX,
          code: Some(hex_bytes(TESTNET_REDEEM_CODE_HEX)),
          ..GenesisAccount::default()
        },
      );
      Some(base_genesis(eth_chain_id, chain, allocs))
    },
    _ => None,
  }
}
