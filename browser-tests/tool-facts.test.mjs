import assert from 'node:assert/strict';
import {test} from 'node:test';
import {activityToolFields, exactTime, toolFields} from '../web/tool-facts.mjs';

test('a late nonzero exit keeps its host verdict, both receipts and duration basis', () => {
  const verdict = {execution:true, execution_basis:'host_verdict', tool_error:null, nonzero_exit:1};
  const item = {
    facts:{domain:'tool', status:'completed'}, reliability_verdict:verdict,
    received_ms:9999, terminal_received_ms:10000, start_observed:true,
    duration_ms:0, duration_basis:'source_timestamps', gap_observed:true,
    inspection:{operation:'PRIVATE'}, trace_call_id:'PRIVATE',
  };
  const fields = activityToolFields(item);
  assert.deepEqual(fields, toolFields({
    host:'completed', verdict, first_ms:9999, result_ms:10000,
    start_observed:true, duration_ms:'0', duration_basis:'source_timestamps', gap:true,
  }, exactTime));
  assert.deepEqual(Object.fromEntries(fields), {
    Host:'Completed', Execution:'Reported success', 'Tool error':'Unknown', Process:'Exit 1',
    Duration:'0 ms · source timestamps', 'First receipt':'1970-01-01 00:00:09.999 UTC · start seen',
    'Result receipt':'1970-01-01 00:00:10.000 UTC', Coverage:'Missing observations',
  });
});

test('the collector decides whether raw observations support a verdict', () => {
  const item = {facts:{domain:'tool', status:'conflict'}, received_ms:1, execution_success:true,
    tool_error:false, inspection:{exit_code:7}, reliability_verdict:{execution:null, tool_error:null}};
  const fields = Object.fromEntries(activityToolFields(item));
  assert.equal(fields.Execution, 'Unknown');
  assert.equal(fields['Tool error'], 'Unknown');
  assert.equal(fields.Process, undefined);
  assert.equal(fields['Result receipt'], 'No result observed');
  assert.equal(Object.fromEntries(activityToolFields({...item, reliability_verdict:{
    execution:false, execution_basis:'failed_terminal_phase',
  }})).Execution, 'Failed terminal phase');
  assert.equal(activityToolFields({facts:{domain:'mcp'}}), null);
});
