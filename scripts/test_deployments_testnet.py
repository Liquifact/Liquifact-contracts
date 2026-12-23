#!/usr/bin/env python3
"""Schema and field validation tests for deployments/testnet.json."""

import copy
import json
import re
import tempfile
import unittest
from pathlib import Path
from typing import Any

REPO_ROOT = Path(__file__).resolve().parent.parent
TESTNET_JSON_PATH = REPO_ROOT / "deployments" / "testnet.json"

REQUIRED_TOP_LEVEL_KEYS = (
    "network",
    "networkPassphrase",
    "rpcUrl",
    "deployedAt",
    "deployer",
    "contracts",
)
REQUIRED_ESCROW_KEYS = (
    "contractId",
    "wasmSha256",
    "explorer",
    "initialized",
)
REQUIRED_INITIALIZED_KEYS = (
    "admin",
    "invoice_id",
    "sme_address",
    "amount",
    "yield_bps",
    "maturity",
    "funding_token",
    "treasury",
)

CONTRACT_ID_RE = re.compile(r"^C[A-Z2-7]{55}$")
ACCOUNT_ID_RE = re.compile(r"^G[A-Z2-7]{55}$")
WASM_SHA256_RE = re.compile(r"^[0-9a-f]{64}$")
INVOICE_ID_RE = re.compile(r"^[A-Za-z0-9_]{1,32}$")
POSITIVE_INT_STR_RE = re.compile(r"^[1-9][0-9]*$")


def validate_deployment(data: Any) -> None:
    """Validate the structure and field formats of deployments/testnet.json."""
    if not isinstance(data, dict):
        raise ValueError("Top-level deployment JSON must be an object")

    for key in REQUIRED_TOP_LEVEL_KEYS:
        if key not in data:
            raise ValueError(f"Missing required top-level key: {key}")

    deployer = data["deployer"]
    if not isinstance(deployer, str) or not ACCOUNT_ID_RE.fullmatch(deployer):
        raise ValueError(f"Invalid deployer strkey: {deployer!r}")

    contracts = data["contracts"]
    if not isinstance(contracts, dict) or "liquifact_escrow" not in contracts:
        raise ValueError("Missing contracts.liquifact_escrow object")

    escrow = contracts["liquifact_escrow"]
    if not isinstance(escrow, dict):
        raise ValueError("contracts.liquifact_escrow must be an object")

    for key in REQUIRED_ESCROW_KEYS:
        if key not in escrow:
            raise ValueError(f"Missing required escrow key: {key}")

    contract_id = escrow["contractId"]
    if not isinstance(contract_id, str) or not CONTRACT_ID_RE.fullmatch(contract_id):
        raise ValueError(f"Invalid contractId strkey: {contract_id!r}")

    wasm_sha256 = escrow["wasmSha256"]
    if not isinstance(wasm_sha256, str) or not WASM_SHA256_RE.fullmatch(wasm_sha256):
        raise ValueError(f"Invalid wasmSha256 (expected 64 lowercase hex): {wasm_sha256!r}")

    explorer = escrow["explorer"]
    if not isinstance(explorer, str) or not explorer.endswith(contract_id):
        raise ValueError(f"explorer URL must end with contractId ({contract_id}): {explorer!r}")

    initialized = escrow["initialized"]
    if not isinstance(initialized, dict):
        raise ValueError("contracts.liquifact_escrow.initialized must be an object")

    for key in REQUIRED_INITIALIZED_KEYS:
        if key not in initialized:
            raise ValueError(f"Missing required initialized key: {key}")

    for account_field in ("admin", "sme_address", "treasury"):
        value = initialized[account_field]
        if not isinstance(value, str) or not ACCOUNT_ID_RE.fullmatch(value):
            raise ValueError(f"Invalid {account_field} strkey: {value!r}")

    funding_token = initialized["funding_token"]
    if not isinstance(funding_token, str) or not CONTRACT_ID_RE.fullmatch(funding_token):
        raise ValueError(f"Invalid funding_token strkey: {funding_token!r}")

    invoice_id = initialized["invoice_id"]
    if not isinstance(invoice_id, str) or not INVOICE_ID_RE.fullmatch(invoice_id):
        raise ValueError(f"Invalid invoice_id: {invoice_id!r}")

    yield_bps = initialized["yield_bps"]
    if isinstance(yield_bps, bool) or not isinstance(yield_bps, int) or not (0 <= yield_bps <= 10000):
        raise ValueError(f"Invalid yield_bps (expected int in 0..=10000): {yield_bps!r}")

    amount = initialized["amount"]
    if not isinstance(amount, str) or not POSITIVE_INT_STR_RE.fullmatch(amount):
        raise ValueError(f"Invalid amount (expected positive integer string): {amount!r}")


def validate_deployment_file(path: Path) -> dict[str, Any]:
    """Load JSON from path and validate it."""
    data = json.loads(path.read_text(encoding="utf-8"))
    validate_deployment(data)
    return data


class TestDeploymentsTestnet(unittest.TestCase):
    def setUp(self) -> None:
        self.valid_data = json.loads(TESTNET_JSON_PATH.read_text(encoding="utf-8"))

    def _assert_temp_file_fails(self, mutated: dict[str, Any], expected_pattern: str) -> None:
        with tempfile.TemporaryDirectory() as tmpdir:
            temp_path = Path(tmpdir) / "testnet.json"
            temp_path.write_text(json.dumps(mutated), encoding="utf-8")
            with self.assertRaisesRegex(ValueError, expected_pattern):
                validate_deployment_file(temp_path)

    def test_current_testnet_json_passes(self) -> None:
        data = validate_deployment_file(TESTNET_JSON_PATH)
        escrow = data["contracts"]["liquifact_escrow"]
        init = escrow["initialized"]

        for key in REQUIRED_TOP_LEVEL_KEYS:
            self.assertIn(key, data)
        self.assertRegex(escrow["contractId"], CONTRACT_ID_RE)
        self.assertRegex(init["funding_token"], CONTRACT_ID_RE)
        self.assertRegex(data["deployer"], ACCOUNT_ID_RE)
        self.assertRegex(init["admin"], ACCOUNT_ID_RE)
        self.assertRegex(init["sme_address"], ACCOUNT_ID_RE)
        self.assertRegex(init["treasury"], ACCOUNT_ID_RE)
        self.assertRegex(escrow["wasmSha256"], WASM_SHA256_RE)
        self.assertTrue(escrow["explorer"].endswith(escrow["contractId"]))
        self.assertRegex(init["invoice_id"], INVOICE_ID_RE)
        self.assertIsInstance(init["yield_bps"], int)
        self.assertNotIsInstance(init["yield_bps"], bool)
        self.assertGreaterEqual(init["yield_bps"], 0)
        self.assertLessEqual(init["yield_bps"], 10000)
        self.assertIsInstance(init["amount"], str)
        self.assertRegex(init["amount"], POSITIVE_INT_STR_RE)

    def test_missing_top_level_key_fails(self) -> None:
        mutated = copy.deepcopy(self.valid_data)
        del mutated["rpcUrl"]
        self._assert_temp_file_fails(mutated, "Missing required top-level key: rpcUrl")

    def test_corrupted_contract_id_fails(self) -> None:
        mutated = copy.deepcopy(self.valid_data)
        mutated["contracts"]["liquifact_escrow"]["contractId"] = (
            "G" + mutated["contracts"]["liquifact_escrow"]["contractId"][1:]
        )
        self._assert_temp_file_fails(mutated, "Invalid contractId")

    def test_corrupted_funding_token_fails(self) -> None:
        mutated = copy.deepcopy(self.valid_data)
        mutated["contracts"]["liquifact_escrow"]["initialized"]["funding_token"] = "C123"
        self._assert_temp_file_fails(mutated, "Invalid funding_token")

    def test_corrupted_account_strkeys_fail(self) -> None:
        mutated_deployer = copy.deepcopy(self.valid_data)
        mutated_deployer["deployer"] = "C" + mutated_deployer["deployer"][1:]
        self._assert_temp_file_fails(mutated_deployer, "Invalid deployer")

        for field in ("admin", "sme_address", "treasury"):
            with self.subTest(field=field):
                mutated = copy.deepcopy(self.valid_data)
                mutated["contracts"]["liquifact_escrow"]["initialized"][field] = "GSHORT"
                self._assert_temp_file_fails(mutated, f"Invalid {field}")

    def test_corrupted_wasm_sha256_fails(self) -> None:
        for bad_hash in ("a" * 63, "A" * 64):
            with self.subTest(bad_hash=bad_hash):
                mutated = copy.deepcopy(self.valid_data)
                mutated["contracts"]["liquifact_escrow"]["wasmSha256"] = bad_hash
                self._assert_temp_file_fails(mutated, "Invalid wasmSha256")

    def test_corrupted_explorer_fails(self) -> None:
        mutated = copy.deepcopy(self.valid_data)
        mutated["contracts"]["liquifact_escrow"]["explorer"] = (
            "https://stellar.expert/explorer/testnet/contract/WRONG"
        )
        self._assert_temp_file_fails(mutated, "explorer URL must end with contractId")

    def test_corrupted_invoice_id_fails(self) -> None:
        for bad_id in ("", "INV-0001", "A" * 33):
            with self.subTest(bad_id=bad_id):
                mutated = copy.deepcopy(self.valid_data)
                mutated["contracts"]["liquifact_escrow"]["initialized"]["invoice_id"] = bad_id
                self._assert_temp_file_fails(mutated, "Invalid invoice_id")

    def test_corrupted_yield_bps_fails(self) -> None:
        for bad_bps in (-1, 10001, True, "800"):
            with self.subTest(bad_bps=bad_bps):
                mutated = copy.deepcopy(self.valid_data)
                mutated["contracts"]["liquifact_escrow"]["initialized"]["yield_bps"] = bad_bps
                self._assert_temp_file_fails(mutated, "Invalid yield_bps")

    def test_corrupted_amount_fails(self) -> None:
        for bad_amount in ("0", "-100", "100.5", "abc", 1000):
            with self.subTest(bad_amount=bad_amount):
                mutated = copy.deepcopy(self.valid_data)
                mutated["contracts"]["liquifact_escrow"]["initialized"]["amount"] = bad_amount
                self._assert_temp_file_fails(mutated, "Invalid amount")


if __name__ == "__main__":
    unittest.main()
