import json,subprocess,sys,os
ROOT=os.getcwd()
BIN=ROOT+"/target/fast/examples/octilinear_nested"
nested=["apps/demo/data/arqlet-object.json"]+["benchmarks/datasets/%s.json"%n for n in "activity-order arqlet-pipeline bpmn-pools can-bus cloud-architecture deployment-cluster er-diagram network-vlan org-chart uml-class vehicle-zonal workflow-dag".split()]
native=["benchmarks/datasets/metro-map.json","benchmarks/datasets/vehicle-metro.json"]
arms0={
 "base":{},
 "compact":{"octilinearCompact":True},
 "links":{"octilinearLinks":True},
 "both":{"octilinearCompact":True,"octilinearLinks":True},
 "refine":{"octilinearRefine":True,"busStyle":"lines"},
 "refine+both":{"octilinearRefine":True,"busStyle":"lines","octilinearCompact":True,"octilinearLinks":True},
}
arms={k:arms0[k] for k in os.environ.get("ARMS","base,compact,both").split(",")}
out=open(sys.argv[1],"w")
for f in nested+native:
    name=os.path.basename(f)[:-5]
    over={"defaultDirection":"auto","defaultStrategy":"octilinear","containerDirections":None} if f in nested else {}
    for a,o in arms.items():
        r=subprocess.run(["nice",BIN,f,json.dumps(o),json.dumps(over)],capture_output=True,text=True,env=dict(os.environ,LIMIT="1000"))
        if r.returncode: print(name,a,"FAIL",r.stderr[-300:]); continue
        d=json.loads(r.stdout); d.update(view=name,arm=a)
        out.write(json.dumps(d)+"\n"); out.flush()
