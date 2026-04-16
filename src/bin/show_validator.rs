use k256::ecdsa::SigningKey;
use k256::elliptic_curve::sec1::ToEncodedPoint;
use std::fs;

use dahb_node::types::Address;

fn main() {
    let path = "validator_sk.hex";

    let sk_hex = fs::read_to_string(path).expect("read validator_sk.hex");
    let sk_bytes = hex::decode(sk_hex.trim()).expect("hex decode");

    if sk_bytes.len() != 32 {
        panic!("validator_sk.hex must be 32 bytes");
    }

    let sk = SigningKey::from_slice(&sk_bytes).expect("load signing key");

    // 🔑 Public key (compressed 33 bytes)
    let pk = sk.verifying_key().to_encoded_point(true);
    let pubkey33 = pk.as_bytes();

    // 📬 Address
    let addr = Address::from_pubkey_sec1(pubkey33).expect("addr_from_pubkey");

    println!("Validator info:");
    println!("addr32    = {}", addr.to_hex0x());
    println!("pubkey33  = {}", hex::encode(pubkey33));
}
