R=/Users/benjaminbecker/Workspace/arqlet/.claude/worktrees/agent-a4405994cf1e04b59
for d in cloud-architecture activity-order deployment-cluster state-order state-tcp workflow-dag arqlet-pipeline org-chart uml-class er-diagram bpmn-pools network-vlan petri-net; do
  f=$R/benchmarks/datasets/$d.json; [ -f $f ] || f=$R/benchmarks/inputs/$d.json
  $R/target/release/bench --graph $f --limit 100 --threads 1,4 --name $d 2>/dev/null | tail -1
done
