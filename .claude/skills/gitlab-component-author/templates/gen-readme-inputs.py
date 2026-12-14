"""Rewrite the README input tables from the spec of each component. --check only reports.

Copy to .gitlab/scripts/gen-readme-inputs.py. Needs PyYAML (pip install pyyaml).
Each table sits between <!-- inputs:NAME --> and <!-- /inputs -->, and NAME is the component name:
the spec is the first YAML document of templates/NAME.yml or templates/NAME/template.yml.
"""

import json
import pathlib
import re
import sys

import yaml

root = pathlib.Path(__file__).resolve().parents[2]
readme = root / "README.md"
text = readme.read_text()


def cell(value):
    if isinstance(value, bool):
        return str(value).lower()
    if isinstance(value, (list, dict)):
        return json.dumps(value)
    return str(value)


def spec_of(name):
    for path in (root / "templates" / f"{name}.yml", root / "templates" / name / "template.yml"):
        if path.is_file():
            return next(yaml.safe_load_all(path.read_text()))["spec"]["inputs"]
    sys.exit(f"gen-readme-inputs: no templates/{name}.yml or templates/{name}/template.yml")


def table(name):
    rows = ["| Input | Type | Default | Description |", "|---|---|---|---|"]
    for key, item in spec_of(name).items():
        default = cell(item["default"]) if "default" in item else "*(required)*"
        desc = item.get("description", "").replace("|", "\\|")
        rows.append(f"| `{key}` | `{item.get('type', 'string')}` | `{default}` | {desc} |")
    return "\n".join(rows)


new = re.sub(
    r"(<!-- inputs:(\S+) -->\n).*?(\n<!-- /inputs -->)",
    lambda m: m.group(1) + table(m.group(2)) + m.group(3),
    text,
    flags=re.DOTALL,
)
if "--check" in sys.argv:
    if new != text:
        print("README.md inputs table is stale: run gen-readme-inputs.py", file=sys.stderr)
        sys.exit(1)
else:
    readme.write_text(new)
