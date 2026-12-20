"""Produce a deterministic copy of the service contract from the workspace root."""

import argparse
import json
from pathlib import Path
import re

parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("--check", action="store_true")
args = parser.parse_args()
spec = json.loads(Path("schema.json").read_text())
ids = set()
for path, methods in spec["paths"].items():
    for method, operation in methods.items():
        name = re.sub("[^a-zA-Z0-9]+", "_", path).strip("_")
        operation_id = operation.setdefault("operationId", f"{name}_{method}")
        if operation_id in ids:
            raise ValueError(f"Duplicate operation ID {operation_id}")
        ids.add(operation_id)

# Drop prose from the client view, retaining required response descriptions.
for methods in spec["paths"].values():
    for op in methods.values():
        op.pop("description", None)
        op.pop("summary", None)
        for response in op["responses"].values():
            response["description"] = ""
        for param in op.get("parameters", []):
            param.pop("description", None)
for schema in spec["components"]["schemas"].values():
    schema.pop("description", None)
    for field, prop in schema.get("properties", {}).items():
        prop.pop("description", None)
        # Poem wraps annotated references in allOf, duplicating MatchFormat
        # and NotificationKind in Typify. Preserve any real extra constraints.
        parts = prop.get("allOf", [])
        if (set(prop) == {"allOf"} and len(parts) == 2
                and set(parts[0]) == {"$ref"} and set(parts[1]) == {"description"}):
            schema["properties"][field] = parts[0]

output = Path(__file__).with_name("api.json")
contents = json.dumps(spec, sort_keys=True, indent=2) + "\n"
if args.check:
    if output.read_text() != contents:
        raise SystemExit("Stale agon_client/api.json. Run make generate-client-spec.")
else:
    output.write_text(contents)
