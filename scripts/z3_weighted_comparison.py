#!/usr/bin/env python3
"""Fresh-process Z3 comparisons for the existing repeated and graded rows."""
import argparse
import json
import subprocess
from pathlib import Path

import datalog_scaling_run as timing
import datalog_z3_run as shared
from subset_schedule_comparison import check_assignment
from provenance import machine_record

parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument('--ergodis', type=Path, required=True)
parser.add_argument('--python', type=Path, required=True)
parser.add_argument('--work', type=Path, required=True)
parser.add_argument('--output', type=Path, required=True)
parser.add_argument('--raw-jsonl', type=Path, required=True)
args = parser.parse_args()
args.work.mkdir(parents=True, exist_ok=True)
native = shared.retained(args.ergodis)
native['recipe'] = 'nix develop path:./nix -c cargo build --release --example negative_control_tier'
value = {'schema': 'ergodis-weighted-z3-v1', 'host': machine_record(), 'ergodis': native,
         'cpu_controls_before': shared.cpu_controls(),
         'control_source': 'scripts/subset_schedule_control.py',
         'control_sha256': shared.sha(shared.ROOT / 'scripts/subset_schedule_control.py'),
         'z3_package': 'z3-solver==4.16.0.0',
         'protocol': 'fresh process, CPU 3, rotated arms; startup, model construction, solve and output included; seven completed rounds, three bounded rounds; Z3 solve limit 5 seconds and process limit 30 seconds; shared host',
         'results': {}}
with args.raw_jsonl.open('w', buffering=1) as raw:
    for name, expected in [('W1', 1), ('W2', 60), ('W3', 300)]:
        instance = json.loads(subprocess.check_output([str(args.ergodis), 'emit', name], text=True))
        path = args.work / (name + '.json')
        path.write_text(json.dumps(instance, sort_keys=True) + '\n')
        arms = ['ergodis', 'z3_pb'] + ([] if name == 'W1' else ['z3_int'])
        samples = {arm: [] for arm in arms}
        for round_index in range(7):
            shift = round_index % len(arms)
            for arm in arms[shift:] + arms[:shift]:
                rows = samples[arm]
                if len(rows) >= 3 and any(row['status'] != 'ok' for row in rows):
                    continue
                command = [str(args.ergodis), 'solve', name, '1'] if arm == 'ergodis' else [str(args.python), str(shared.ROOT / 'scripts/subset_schedule_control.py'), str(path), 'z3', '--workers', '1', '--limit', '5', '--encoding', arm.split('_')[1]]
                stdout = args.work / (name + '-' + arm + '.stdout')
                load = timing.loadavg()
                sample = timing.timed(command, stdout, 30, '3')
                sample.update(case=name, arm=arm, round=round_index, loadavg=load)
                failure = timing.failure_status(sample)
                if failure:
                    sample['status'] = failure
                else:
                    result = json.loads(stdout.read_text())
                    sample.update(status=result['status'], result=result)
                    if arm != 'ergodis' and result['answer'] is not None:
                        check_assignment(instance, result['assignment'])
                    if sample['status'] == 'ok' and result['answer'] != expected:
                        raise RuntimeError(f'{name}: exact answers disagree')
                rows.append(sample)
                raw.write(json.dumps(sample, sort_keys=True) + '\n')
        result = {'input_recipe': ['negative_control_tier', 'emit', name],
                  'input_kind': instance['kind'], 'input_sha256': shared.sha(path),
                  'answer': expected, 'arms': {}}
        for arm, rows in samples.items():
            if all(row['status'] == 'ok' for row in rows):
                result['arms'][arm] = dict(shared.summarize(rows), status='ok')
            else:
                result['arms'][arm] = dict(shared.summarize(rows), status='bounded', completed_samples=sum(row['status'] == 'ok' for row in rows))
        value['results'][name] = result
        args.output.write_text(json.dumps(value, indent=2, sort_keys=True) + '\n')
        print(name, {arm: (row['status'], row['wall_ms']['median']) for arm, row in result['arms'].items()}, flush=True)
