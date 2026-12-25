import importlib.util
import json
import time
from pathlib import Path
import threading
import unittest
import urllib.request
import urllib.error
from http.server import ThreadingHTTPServer

ROOT=Path(__file__).resolve().parent
spec=importlib.util.spec_from_file_location("demo_server",ROOT/"server.py")
module=importlib.util.module_from_spec(spec)
spec.loader.exec_module(module)

class StaticTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.server=ThreadingHTTPServer(("127.0.0.1",0),module.Handler)
        cls.thread=threading.Thread(target=cls.server.serve_forever,daemon=True)
        cls.thread.start()
        cls.base=f"http://127.0.0.1:{cls.server.server_port}"
    @classmethod
    def tearDownClass(cls):
        cls.server.shutdown();cls.server.server_close();cls.thread.join()
    def test_packages_are_served(self):
        with urllib.request.urlopen(f"{self.base}/packages/viewer/svg.js",timeout=10) as response:
            self.assertEqual(response.status,200)
            self.assertIn(b"export",response.read())
    def test_local_examples_are_served_only_from_their_folder(self):
        import tempfile
        with tempfile.TemporaryDirectory() as folder:
            root=Path(folder)/"examples";root.mkdir()
            (root/"tiny.json").write_text('{"nodes":[{"id":"a"}],"edges":[]}')
            (root/"tiny.meta.json").write_text('{"title":"Tiny","overview":true}')
            (Path(folder)/"secret.json").write_text("{}")
            module.LOCAL.update(root=root.resolve(),index=module.local_index(root.resolve()))
            try:
                with urllib.request.urlopen(f"{self.base}/local/index.json",timeout=10) as response:
                    index=json.loads(response.read())
                self.assertEqual([(e["name"],e["url"],e["nodes"],e["overview"]) for e in index],[("local-tiny","/local/tiny.json",1,True)])
                with urllib.request.urlopen(f"{self.base}/local/tiny.json",timeout=10) as response:
                    self.assertEqual(json.loads(response.read())["nodes"][0]["id"],"a")
                for path in ["/local/../secret.json","/local/%2e%2e/secret.json","/local/%2e%2e%2fsecret.json","/local/tiny.meta.json","/local/missing.json"]:
                    with self.subTest(path=path),self.assertRaises(urllib.error.HTTPError) as caught:
                        urllib.request.urlopen(f"{self.base}{path}",timeout=10)
                    self.assertEqual(caught.exception.code,404)
            finally:
                module.LOCAL.update(root=None,index=[])
    def test_packages_do_not_escape_their_root(self):
        for path in ["/packages/../apps/playground/server.py","/packages/%2e%2e/apps/playground/server.py","/packages/viewer/"]:
            with self.subTest(path=path),self.assertRaises(urllib.error.HTTPError) as caught:
                urllib.request.urlopen(f"{self.base}{path}",timeout=10)
            self.assertEqual(caught.exception.code,404)

class BackendTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.server=ThreadingHTTPServer(("127.0.0.1",0),module.Handler)
        cls.thread=threading.Thread(target=cls.server.serve_forever,daemon=True)
        cls.thread.start()
        cls.url=f"http://127.0.0.1:{cls.server.server_port}/api/op"
    @classmethod
    def tearDownClass(cls):
        cls.server.shutdown();cls.server.server_close();cls.thread.join()
    def request(self,payload,origin=None):
        headers={"Content-Type":"application/json"}
        if origin: headers["Origin"]=origin
        request=urllib.request.Request(self.url,json.dumps(payload).encode(),headers)
        return urllib.request.urlopen(request,timeout=20)
    def request_json(self,payload):
        with self.request(payload) as response:return json.load(response)
    def test_native_refinement(self):
        snapshot=json.loads((ROOT/"generated/snapshot.json").read_text())
        with self.request({"op":"refine","snapshot":snapshot,"expectedRevision":snapshot["revision"],"expectedLayoutVersion":snapshot.get("layoutVersion",0)}) as response:
            result=json.load(response)["snapshot"]
        self.assertEqual(result["graph"],snapshot["graph"])
        self.assertEqual(result["revision"],snapshot["revision"])
        self.assertEqual(result["layoutVersion"],snapshot.get("layoutVersion",0)+1)
    def test_threaded_refinement_matches_serial(self):
        snapshot=json.loads((ROOT/"generated/snapshot.json").read_text())
        base={"op":"refine","snapshot":snapshot,"expectedRevision":snapshot["revision"],"expectedLayoutVersion":snapshot.get("layoutVersion",0)}
        with self.request(base) as response:serial=json.load(response)
        with self.request({**base,"threads":4}) as response:threaded=json.load(response)
        self.assertEqual(threaded,serial)
    def test_edit_operation_runs_at_backend(self):
        snapshot=json.loads((ROOT/"generated/snapshot.json").read_text())
        source=snapshot["graph"]["nodes"][0]["id"]
        with self.request({"op":"add","snapshot":snapshot,"expectedRevision":snapshot["revision"],"sourceId":source,"label":"Backend node"}) as response:
            result=json.load(response)["snapshot"]
        self.assertEqual(result["revision"],snapshot["revision"]+1)
    def test_query_runs_at_the_backend(self):
        # ADR 0021, M5b: the operation `query` through the backend (the native binary built with the cargo feature `query`).
        snapshot=json.loads((ROOT/"generated/snapshot.json").read_text())
        with self.request({"op":"query","snapshot":snapshot,"query":"MATCH (n) RETURN count(*)"}) as response:
            result=json.load(response)
        if not result.get("ok") and "not built into" in result.get("error",""):
            self.skipTest("the layout command was built without the feature `query`")
        self.assertTrue(result["ok"],result)
        # The query reads the whole graph, whatever the snapshot's view limit (the input may be larger than the limit).
        self.assertEqual(result["rows"][0][0],len(json.loads((ROOT/"generated/graph.json").read_text())["nodes"]))
    def test_an_overview_with_a_lens_runs_at_the_backend(self):
        # ADR 0034, #530: the playground's Grouping selector in backend mode: the default is the containment lens, `lens` and `lenses`
        # switch the grouping. Expected values come from the graph below, not from the engine.
        nodes=[];edges=[]
        for t in ("front","back"):
            nodes.append({"id":t,"kind":"deployment","label":t})
            for kind in ("service","queue"):
                nodes.append({"id":f"{t}/{kind}","kind":kind,"label":kind,"parentId":t})
            edges.append({"id":f"{t}-e","kind":"call","source":f"{t}/service","target":f"{t}/queue"})
        graph={"nodes":nodes,"edges":edges}
        def ask(extra):
            with self.request({"op":"overview","graph":graph,**extra}) as response:
                result=json.load(response)
            self.assertTrue(result["ok"],result)
            return result["overview"]
        def roots(o): return sorted(i for i,p in zip(o["ids"],o["parent"]) if p<0)
        default=ask({})
        self.assertEqual(roots(default),["back","front"])
        self.assertFalse([i for i in default["ids"] if i.startswith("group:")])
        leaves=[n for n in nodes if not any(m.get("parentId")==n["id"] for m in nodes)]
        lens={"groups":{n["id"]:[n["kind"]] for n in leaves}}
        grouped=ask({"lenses":{"kind":lens},"lens":"kind"})
        want=sorted({f"group:{n['parentId']}:{n['kind']}" for n in leaves})
        self.assertEqual(sorted(i for i in grouped["ids"] if i.startswith("group:")),want)
        old=ask({"lenses":{"communities":{"options":{"containment":False}}},"lens":"communities"})
        self.assertEqual(roots(old),["back","front"])
        self.assertGreater(len(old["ids"]),0)
    def test_an_overview_with_boxes_and_colours_runs_at_the_backend(self):
        # ADR 0034 sections 14 and 17: the playground's leaf shape and colour controls in backend mode: `leafShape: "box"` gives the
        # leaves' box sizes and merged edges with their count, `options.colorBy` one colour index per node and a purity per cluster.
        node=lambda i,k,p=None:{"id":i,"kind":k,"label":i,"parentId":p}
        graph={"nodes":[node("c","crate"),node("a","fn","c"),node("b","fn","c"),node("d","method","c"),node("o","fn")],
               "edges":[{"id":"e1","kind":"call","source":"a","target":"b"},{"id":"e2","kind":"call","source":"a","target":"b"},
                        {"id":"e3","kind":"call","source":"b","target":"d"}]}
        def ask(extra):
            with self.request({"op":"overview","graph":graph,**extra}) as response:
                result=json.load(response)
            self.assertTrue(result["ok"],result)
            return result["overview"]
        plain=ask({"options":{"communities":0}})
        self.assertNotIn("boxWidth",plain);self.assertNotIn("colors",plain)
        boxed=ask({"options":{"communities":0},"leafShape":"box"})
        ids=boxed["ids"]
        self.assertEqual(sorted(i for i,w in zip(ids,boxed["boxWidth"]) if w>0),["a","b","d","o"])
        self.assertEqual(boxed["boxWidth"][ids.index("c")],0)
        self.assertEqual([w for w in boxed["edgeWeight"] if w>1],[2])
        coloured=ask({"options":{"communities":0,"colorBy":"kind"}})
        self.assertEqual(coloured["colors"]["values"],["crate","fn","method"])
        by_id=dict(zip(coloured["ids"],coloured["colors"]["color"]))
        self.assertEqual((by_id["a"],by_id["b"],by_id["d"],by_id["c"]),(1,1,2,0))
        import urllib.error
        with self.assertRaises(urllib.error.HTTPError) as refused:
            self.request({"op":"overview","graph":graph,"options":{"nodeRadius":4},"leafShape":"box"})
        self.assertEqual(refused.exception.code,400);self.assertIn("nodeRadius",refused.exception.read().decode())
    def test_the_allowlist_covers_every_operation_the_dispatcher_knows(self):
        import re
        # The operations the typed protocol reads (ADR 0019): every op name its parser matches.
        source=(ROOT/"../../crates/runtime/src/protocol.rs").read_text()
        start=source.index("pub fn from_value(")
        body=source[start:source.index("pub fn to_value(",start)]
        known=set(re.findall(r'Some\("([A-Za-z]+)"\)',body))|set(re.findall(r'"([a-z][A-Za-z]+)"\s*(?:=>|\|)',body))
        known.add("refineProgressive")
        self.assertTrue({"move","intent","restore","import"}<=known,known)
        self.assertEqual(sorted(known-module.OPERATIONS),[],"operations the dispatcher knows but the backend refuses")
    def session(self,payload):
        request=urllib.request.Request(self.url.replace("/api/op","/api/session"),json.dumps(payload).encode(),{"Content-Type":"application/json"})
        try:
            with urllib.request.urlopen(request,timeout=30) as response:return response.status,json.load(response)
        except urllib.error.HTTPError as error:return error.code,json.load(error)
    def test_a_backend_session_keeps_the_view(self):
        graph=json.loads((ROOT/"../../examples/fixtures/small.json").read_text())
        status,opened=self.session({"session":"open"})
        self.assertEqual(status,200);key=opened["session"]
        self.assertEqual(len(key),32,"a random key, not the process's number")
        status,imported=self.session({"session":key,"request":{"op":"import","graph":graph,"limit":100}})
        self.assertEqual(status,200);self.assertIn("scene",imported);self.assertNotIn("snapshot",imported)
        # The change alone: no snapshot travels.
        status,toggled=self.session({"session":key,"request":{"op":"toggle","nodeId":"root"}})
        self.assertEqual((status,toggled["collapsedIds"]),(200,["root"]))
        status,stale=self.session({"session":key,"request":{"op":"toggle","nodeId":"root","expectedLayoutVersion":0}})
        self.assertEqual((status,stale["error"]),(400,"Stale view request"))
        status,exported=self.session({"session":key,"request":{"op":"export"}})
        self.assertEqual(exported["snapshot"]["collapsedIds"],["root"])
        status,refused=self.session({"session":key,"request":{"op":"rm -rf"}})
        self.assertEqual(status,400)
        self.assertEqual(self.session({"session":key,"close":True})[0],200)
        self.assertEqual(self.session({"session":key,"request":{"op":"export"}}),(404,{"ok":False,"error":"Unknown session"}))
        self.assertEqual(self.session({"session":"guessed","request":{"op":"export"}})[0],404)
    def test_a_scene_difference_at_the_backend(self):
        # ADR 0023 D1 (provisional): a render-only client gets the difference from the version it holds, in a session and
        # between two snapshots; another version is refused.
        graph=json.loads((ROOT/"../../examples/fixtures/small.json").read_text())
        status,opened=self.session({"session":"open"})
        self.assertEqual(status,200);key=opened["session"]
        ask=lambda request:self.session({"session":key,"request":request})[1]
        self.assertTrue(ask({"op":"import","graph":graph,"limit":100,"scene":False})["ok"])
        whole=ask({"op":"sceneDifference"})
        self.assertTrue(whole["ok"],whole);self.assertEqual(whole["scene"],ask({"op":"scene"})["scene"])
        self.assertTrue(ask({"op":"toggle","nodeId":"root","scene":False})["ok"])
        # #1233: a collapse leaves nothing to keep, so the difference is no shorter and the whole scene comes, saying so.
        collapsed=ask({"op":"sceneDifference","from":whole["to"]})
        self.assertEqual((collapsed["from"],collapsed["reason"]),(whole["to"],"differenceNotSmaller"))
        self.assertEqual(collapsed["scene"],ask({"op":"scene"})["scene"])
        self.assertTrue(ask({"op":"patch","scene":False,"patch":{"changeNodes":[{"id":"root","label":"Renamed"}]}})["ok"])
        answer=ask({"op":"sceneDifference","from":collapsed["to"]})
        self.assertEqual(answer["from"],collapsed["to"]);self.assertNotIn("scene",answer)
        self.assertEqual([n["label"] for n in answer["difference"]["lists"]["nodes"]["changed"]],["Renamed"])
        whole=collapsed
        refused=ask({"op":"sceneDifference","from":whole["to"]})
        self.assertEqual((refused["ok"],refused["reason"],refused["held"]),(False,"otherVersion",answer["to"]))
        self.assertEqual(self.session({"session":key,"close":True})[0],200)
        snapshot=json.loads((ROOT/"generated/snapshot.json").read_text())
        first=self.request_json({"op":"sceneDifference","snapshot":snapshot})
        self.assertEqual(first["scene"],self.request_json({"op":"scene","snapshot":snapshot})["scene"])
        again=self.request_json({"op":"sceneDifference","base":snapshot,"snapshot":snapshot,"from":first["to"]})
        self.assertEqual(again["difference"],{})
    def test_a_backend_session_adds_an_overlay_and_closes_gaps(self):
        # #708 (provisional): overlayAdd and closeGaps are operations of the backend and of its sessions.
        node=lambda i,k:{"id":i,"kind":k,"label":i}
        edge=lambda i,k,s,t:{"id":i,"kind":k,"source":s,"target":t}
        graph={"nodes":[node("p0","person"),node("p1","person"),node("i0","institution"),node("x","tmp")],
               "edges":[edge("k0","knows","p0","p1"),edge("w0","worksAt","p0","i0")]}
        status,opened=self.session({"session":"open"})
        self.assertEqual(status,200);key=opened["session"]
        self.session({"session":key,"request":{"op":"import","graph":graph,"limit":100}})
        status,hidden=self.session({"session":key,"request":{"op":"filter","hide":{"nodeKinds":["institution"],"edgeKinds":["worksAt"],"compact":True}}})
        self.assertEqual(status,200)
        status,added=self.session({"session":key,"request":{"op":"overlayAdd","show":{"nodeKinds":["institution"],"edgeKinds":["worksAt"]}}})
        self.assertEqual(status,200,added)
        status,exported=self.session({"session":key,"request":{"op":"export"}})
        self.assertEqual(exported["snapshot"]["overlay"]["report"]["addedNodes"],["i0"])
        status,refused=self.session({"session":key,"request":{"op":"overlayAdd","show":{"nodeKinds":["planet"]}}})
        self.assertEqual(status,400);self.assertIn("planet",refused["error"])
        self.assertEqual(self.session({"session":key,"close":True})[0],200)
        # The stateless endpoint takes both, too.
        snapshot=exported["snapshot"]
        with self.request({"op":"overlayAdd","snapshot":snapshot,"show":{"nodeKinds":["tmp"]},"expectedRevision":snapshot["revision"],"expectedLayoutVersion":snapshot["layoutVersion"]}) as response:
            self.assertTrue(json.load(response)["ok"])
    def test_a_backend_session_holds_an_overlay_and_refreshes_it(self):
        # #836 (provisional): the session form of openOverlay, overlayPiece and refreshOverlay are operations of the backend's sessions
        # (the precomputed layer of the whole model, #650; not the overlay of #708).
        node=lambda i,p=None:{"id":i,"kind":"k","label":i,**({"parentId":p} if p else {})}
        model={"nodes":[node("A"),node("a1","A"),node("B")],"edges":[{"id":"e1","kind":"c","source":"a1","target":"B"}]}
        def overlay(revision,shift=0):
            boxes=[{"id":n["id"],**({"parentId":n["parentId"]} if "parentId" in n else {}),"x":10*i+shift,"y":2*i,"width":30,"height":10} for i,n in enumerate(model["nodes"])]
            return {"revision":revision,"nodes":boxes,"links":[{"source":"A","target":"B","count":1}]}
        status,opened=self.session({"session":"open"});key=opened["session"]
        send=lambda request:self.session({"session":key,"request":request})
        blocks=lambda revision,ids:self.request_json({"op":"referenceBlocks","graph":model,"revision":revision,"demands":[{"on":"adjacency","ids":ids,"direction":"both"}]})["blocks"]
        status,demand=send({"op":"openOverlay","open":True,"overlay":overlay(1)})
        self.assertEqual(demand["error"],"demand",demand)
        status,top=send({"op":"openOverlay","blocks":blocks(1,["A","B"]),"round":1})
        self.assertEqual((status,top["ok"],top["held"]["revision"]),(200,True,1),top)
        status,refreshed=send({"op":"refreshOverlay","overlay":overlay(2,5)})
        self.assertEqual(refreshed["error"],"demand",refreshed)
        status,stale=send({"op":"refreshOverlay","overlay":overlay(1)})
        self.assertEqual((status,stale["error"]),(400,"stale"))
        status,late=send({"op":"openOverlay","blocks":blocks(1,["A","B"]),"round":1})
        self.assertEqual((status,late["error"]),(400,"stale"))
        status,done=send({"op":"openOverlay","blocks":blocks(2,["A","B"]),"round":1})
        self.assertEqual((status,done["ok"],done["refreshed"]),(200,True,{"from":1,"to":2}),done)
        status,piece=send({"op":"overlayPiece","revision":3,"cursor":0,"nodes":overlay(3)["nodes"][:1]})
        self.assertEqual((status,piece["cursor"]),(200,1),piece)
        status,wrong=send({"op":"overlayPiece","revision":3,"cursor":0,"nodes":[]})
        self.assertEqual((status,wrong["error"],wrong["expected"]),(400,"cursor",1))
        self.assertEqual(self.session({"session":key,"close":True})[0],200)
    def test_a_backend_session_holds_a_revision_and_a_restart_answers_gone(self):
        # ADR 0057 (provisional): a hold keeps a revision across writes; the sessions process that restarts loses it: `gone`, not a
        # read of whatever revision has that number.
        graph=json.loads((ROOT/"../../examples/fixtures/small.json").read_text())
        status,opened=self.session({"session":"open"});key=opened["session"]
        send=lambda request:self.session({"session":key,"request":request})
        self.assertEqual(send({"op":"import","graph":graph,"limit":100,"scene":False})[0],200)
        self.assertEqual(send({"op":"holdBudget","count":1})[0],200)
        status,held=send({"op":"hold"});self.assertEqual(status,200)
        serial=send({"op":"exportRows","limit":3})
        self.assertEqual(send({"op":"patch","scene":False,"patch":{"nodes":[{"id":"held-x","kind":"service","label":"X"}]}})[0],200)
        self.assertNotEqual(send({"op":"exportRows","limit":3}),serial)
        self.assertEqual(send({"op":"exportRows","limit":3,"hold":held["hold"]}),serial)
        self.assertEqual(send({"op":"hold"})[1]["error"],"overBudget")
        module.SESSIONS._stop()
        status,gone=send({"op":"exportRows","limit":3,"hold":held["hold"]})
        self.assertEqual((status,gone["error"],gone["reason"]),(404,"gone","restarted"))
    def test_a_backend_session_runs_a_batch_as_one_change(self):
        # Provisional (#497): begin, several writes, commit: one revision and the net change; a refused write changes nothing;
        # the answers are the engine's (the backend adds no semantics); a begin at an old revision is refused (the stale commit itself
        # needs a second writer inside the engine and is covered by the engine-client test with a mocked engine).
        graph=json.loads((ROOT/"../../examples/fixtures/small.json").read_text())
        status,opened=self.session({"session":"open"});key=opened["session"]
        run=lambda request:self.session({"session":key,"request":request})
        self.assertEqual(run({"op":"import","graph":graph,"limit":100,"scene":False})[0],200)
        status,begun=run({"op":"batch","action":"begin"})
        self.assertEqual((status,begun["batch"]["open"]),(200,True),begun)
        start=begun["batch"]["startRevision"]
        w1=run({"op":"batch","action":"write","patch":{"nodes":[{"id":"c","kind":"symbol","label":"C","parentId":"root"}]},"payload":{"nodes":{"c":{"owner":"x"}}}})
        w2=run({"op":"batch","action":"write","patch":{"edges":[{"id":"ac","kind":"calls","source":"a","target":"c"}]}})
        w3=run({"op":"batch","action":"write","payload":{"nodes":{"a":{"tag":"t"}}}})
        self.assertEqual([w1[0],w2[0],w3[0]],[200,200,200]);self.assertEqual(w3[1]["batch"]["writes"],3)
        status,refused=run({"op":"batch","action":"write","patch":{"removeNodes":["nope"]}})
        self.assertEqual(status,400,refused)
        self.assertEqual(run({"op":"patch","patch":{"removeEdges":["ab"]}})[0],400,"another write is refused while a batch is open")
        status,done=run({"op":"batch","action":"commit","scene":False})
        self.assertEqual(status,200,done);batch=done["batch"]
        self.assertEqual((batch["committed"],batch["startRevision"],batch["writes"]),(True,start,3))
        self.assertEqual(batch["revision"],start+1,"one revision for the three writes")
        self.assertEqual(batch["net"]["counts"]["nodesCreated"],1);self.assertEqual(batch["net"]["counts"]["edgesCreated"],1)
        self.assertEqual([n["id"] for n in batch["net"]["patch"]["nodes"]],["c"])
        self.assertEqual(batch["net"]["payload"]["nodes"]["a"],{"tag":"t"})
        self.assertEqual(run({"op":"details","nodeId":"c","scene":False})[1]["node"]["properties"]["owner"],"x")
        self.assertEqual(run({"op":"batch","action":"commit"})[0],400,"no batch is open")
        # A batch begun at a revision the session has left is refused.
        status,old=run({"op":"batch","action":"begin","expectedRevision":start})
        self.assertEqual((status,old["error"]),(400,"Stale edit revision"))
        self.assertEqual(run({"op":"batch","action":"begin"})[0],200)
        self.assertEqual(run({"op":"batch","action":"abort"})[1]["batch"]["aborted"],True)
        self.assertEqual(self.session({"session":key,"close":True})[0],200)
    def test_a_backend_session_is_built_in_batches_and_sealed_as_an_import(self):
        # Provisional (#588): begin, append (a retry is taken once, a gap is refused), seal; the result is the import of the whole graph.
        graph=json.loads((ROOT/"../../examples/fixtures/small.json").read_text())
        nodes=sorted(graph["nodes"],key=lambda n:n["id"].encode());edges=sorted(graph["edges"],key=lambda e:e["id"].encode())
        half=len(nodes)//2
        status,whole=self.session({"session":"open"});whole_key=whole["session"]
        self.assertEqual(self.session({"session":whole_key,"request":{"op":"import","graph":{**graph,"nodes":nodes,"edges":edges},"limit":100,"scene":False}})[0],200)
        status,opened=self.session({"session":"open"});key=opened["session"]
        run=lambda request:self.session({"session":key,"request":request})
        status,begun=run({"op":"build","action":"begin"});self.assertEqual(status,200);bid=begun["build"]["buildId"]
        self.assertEqual(run({"op":"build","buildId":bid,"action":"append","seq":0,"edges":edges})[0],200)
        status,again=run({"op":"build","buildId":bid,"action":"append","seq":0,"edges":edges})
        self.assertEqual((status,again["build"]["duplicate"]),(200,True))
        status,gap=run({"op":"build","buildId":bid,"action":"append","seq":2,"nodes":nodes})
        self.assertEqual(gap["error"],"sequenceGap")
        self.assertEqual(run({"op":"build","buildId":bid,"action":"append","seq":1,"nodes":nodes[:half]})[0],200)
        self.assertEqual(run({"op":"build","buildId":bid,"action":"append","seq":2,"nodes":nodes[half:]})[0],200)
        self.assertEqual(run({"op":"scene"})[0],400,"nothing is sealed yet")
        self.assertEqual(run({"op":"build","buildId":bid,"action":"seal","limit":100,"scene":False})[0],200)
        got=run({"op":"export"})[1]["snapshot"]
        want=self.session({"session":whole_key,"request":{"op":"export"}})[1]["snapshot"]
        self.assertEqual(got,want)
        self.assertEqual(self.session({"session":key,"close":True})[0],200)
        self.assertEqual(self.session({"session":whole_key,"close":True})[0],200)
    def test_a_backend_build_reports_progress_and_answers_to_the_process_cap(self):
        # Provisional (#838): `status` is the counters of the open build; `limit` sets the cap on all open builds of the backend process,
        # and a batch over it is refused 400 `tooLarge` with `scope: "process"`, the build unchanged.
        nodes=[{"id":f"n{i}","kind":"fn","label":f"node {i}","parentId":None} for i in range(50)]
        status,opened=self.session({"session":"open"});key=opened["session"]
        run=lambda request:self.session({"session":key,"request":request})
        try:
            bid=run({"op":"build","action":"begin"})[1]["build"]["buildId"]
            self.assertEqual(run({"op":"build","action":"limit","processBytes":1000})[1]["build"],{"processBytes":1000,"held":0})
            status,refused=run({"op":"build","buildId":bid,"action":"append","seq":0,"nodes":nodes})
            self.assertEqual((status,refused["error"],refused["scope"],refused["cap"],refused["held"]),(400,"tooLarge","process",1000,0))
            self.assertEqual(run({"op":"build","buildId":bid,"action":"status"})[1]["build"]["next"],0)
            self.assertEqual(run({"op":"build","action":"limit","processBytes":None})[1]["build"]["processBytes"],None)
            self.assertEqual(run({"op":"build","buildId":bid,"action":"append","seq":0,"nodes":nodes})[0],200)
            status,state=run({"op":"build","buildId":bid,"action":"status"})
            self.assertEqual((status,state["build"]["next"],state["build"]["nodes"]),(200,1,50))
        finally:
            run({"op":"build","action":"limit","processBytes":None})
            self.assertEqual(self.session({"session":key,"close":True})[0],200)
    def test_a_backend_session_takes_a_byte_cap_and_refuses_with_too_large(self):
        # Provisional (#590): `maxBytes` on open (and `sessionLimit` in band); a refusal answers 400 with `tooLarge` and changes nothing.
        graph=json.loads((ROOT/"../../examples/fixtures/small.json").read_text())
        self.assertEqual(self.session({"session":"open","maxBytes":0})[0],400)
        status,opened=self.session({"session":"open","maxBytes":1500});key=opened["session"]
        run=lambda request:self.session({"session":key,"request":request})
        many=[{"id":f"m{i}","kind":"symbol","label":f"m{i}"} for i in range(60)]
        big={"nodes":many+graph["nodes"],"edges":graph["edges"]}
        status,refused=run({"op":"import","graph":big,"limit":1000,"scene":False})
        self.assertEqual((status,refused["error"],refused["cap"]),(400,"tooLarge",1500),refused)
        self.assertEqual(run({"op":"export"})[0],400,"nothing was imported")
        self.assertEqual(run({"op":"sessionLimit","maxBytes":None})[1]["maxBytes"],None)
        self.assertEqual(run({"op":"import","graph":big,"limit":1000,"scene":False})[0],200)
        self.assertEqual(self.session({"session":key,"close":True})[0],200)
    def test_a_backend_session_refines_an_overview_picture_by_its_version(self):
        # Provisional (#490): the first picture within a node budget, a refinement by layout version, a stale one refused.
        nodes=[];edges=[]
        for t in range(3):
            nodes.append({"id":f"t{t}","kind":"dir","label":f"t{t}"})
            for l in range(12):
                nodes.append({"id":f"t{t}/n{l}","kind":"fn","label":"n","parentId":f"t{t}"})
                edges.append({"id":f"t{t}/e{l}","kind":"call","source":f"t{t}/n{l}","target":f"t{t}/n{(l+1)%12}"})
        graph={"nodes":nodes,"edges":edges}
        key=self.session({"session":"open"})[1]["session"]
        options={"communities":0}
        status,first=self.session({"session":key,"request":{"op":"overview","graph":graph,"options":options,"nodeBudget":4}})
        self.assertEqual(status,200,first)
        picture=first["overview"]
        self.assertEqual((len(picture["ids"]),picture["cut"]["total"]),(3,39))
        version=picture["version"]
        status,second=self.session({"session":key,"request":{"op":"overview","options":options,"nodeBudget":20,"refines":version,"start":{"carry":True}}})
        self.assertEqual(status,200,second);self.assertEqual(second["overview"]["version"]["epoch"],version["epoch"]);self.assertGreater(second["overview"]["version"]["n"],version["n"])
        status,stale=self.session({"session":key,"request":{"op":"overview","options":options,"refines":version,"start":{"carry":True}}})
        self.assertEqual(status,400);self.assertTrue(stale.get("stale"),stale)
        status,whole=self.session({"session":key,"request":{"op":"overview","options":options,"refines":second["overview"]["version"],"start":{"carry":True}}})
        self.assertEqual((status,len(whole["overview"]["ids"])),(200,39));self.assertNotIn("cut",whole["overview"])
        self.assertEqual(self.session({"session":key,"close":True})[0],200)
    def views(self,payload):
        request=urllib.request.Request(self.url.replace("/api/op","/api/views"),json.dumps(payload).encode(),{"Content-Type":"application/json"})
        try:
            with urllib.request.urlopen(request,timeout=30) as response:return response.status,json.load(response)
        except urllib.error.HTTPError as error:return error.code,json.load(error)
    def test_backend_sources_views_and_the_view_cache(self):
        # Provisional (#396): keys instead of handles, the backend's clock for leases, the engine's answers otherwise.
        graph=json.loads((ROOT/"../../examples/fixtures/small.json").read_text())
        status,opened=self.views({"op":"openSource","graph":graph})
        if status==400 and "Unsupported" in str(opened):self.skipTest("old backend")
        self.assertEqual(status,200,opened);source=opened["source"]
        self.assertIsInstance(source,str)
        cache={"limit":10,"lease":{"ttlMs":60000},"request":{"op":"scene"},"now":-1}
        status,first=self.views({"op":"viewCache","source":source,"cache":cache})
        self.assertEqual(status,200,first);self.assertEqual(first["sourceRevision"],1);self.assertIn("token",first["lease"])
        self.assertGreater(first["lease"]["expiresAt"],60000-1,"the time is the backend's, not the browser's")
        status,view=self.views({"op":"openView","source":source,"request":{"limit":10}})
        self.assertEqual(status,200,view);self.assertIsInstance(view["view"],str)
        status,scene=self.views({"op":"viewRun","view":view["view"],"request":{"op":"scene"}})
        self.assertEqual((status,scene["ok"]),(200,True))
        self.assertEqual(self.views({"op":"viewRun","view":"guessed","request":{"op":"scene"}})[0],404)
        self.assertEqual(self.views({"op":"rm -rf"})[0],400)
        self.assertEqual(self.views({"op":"cacheStats"})[1]["misses"],1)
        self.assertEqual(self.views({"op":"closeSource","source":source}),(200,{"ok":True,"closed":True}))
        self.assertEqual(self.views({"op":"viewRun","view":view["view"],"request":{"op":"scene"}})[0],404)
    def test_views_requests_are_checked_before_they_reach_the_engine(self):
        graph=json.loads((ROOT/"../../examples/fixtures/small.json").read_text())
        source=self.views({"op":"openSource","graph":graph})[1]["source"]
        status,answer=self.views({"op":"viewCache","source":source,"cache":{"limit":10,"lease":{"ttlMs":module.MAX_LEASE_MS+1}}})
        self.assertEqual(status,400,answer)
        self.assertEqual(self.views({"op":"viewCache","source":source,"cache":{"limit":10,"lease":{"ttlMs":0}}})[0],400)
        self.assertEqual(self.views({"op":"viewCache","source":source,"cache":{"limit":10,"request":{"op":"rm -rf"}}})[0],400)
        self.assertEqual(self.views({"op":"viewRun","view":"x","request":{"op":"rm -rf"}})[0],400)
        self.assertEqual(self.views({"op":"sourceRun","source":source,"request":{"op":"scene"}})[0],400,"a source takes writes only")
        for op in ("scene","patch","trace","rm -rf"):
            self.assertEqual(self.views({"op":"sourceRead","source":source,"request":{"op":op}})[0],400,"a source read is a query, neighbourhood, details or find only: "+op)
        self.assertEqual(self.views({"op":"sourceRead","source":"nope","request":{"op":"query","query":"MATCH (n) RETURN n"}})[0],404)
        status,answer=self.views({"op":"sourceRead","source":source,"request":{"op":"query","query":"MATCH (n) RETURN count(n)"}})
        self.assertEqual(status,200,answer)
        self.assertEqual(self.views({"op":"closeSource","source":source})[0],200)
    def test_backend_sweeps_ended_leases_without_a_request_and_forgets_dropped_keys(self):
        graph=json.loads((ROOT/"../../examples/fixtures/small.json").read_text())
        host=module.SessionHost()
        try:
            status,opened=host.handle_views({"op":"openSource","graph":graph});self.assertEqual(status,200)
            status,leased=host.handle_views({"op":"viewCache","source":opened["source"],"cache":{"limit":10,"lease":{"ttlMs":400},"request":{"op":"scene"}}})
            self.assertEqual(status,200,leased)
            self.assertEqual(host.handle_views({"op":"cacheStats"})[1]["leases"],1)
            time.sleep(0.8);host.sweep()
            stats=host.handle_views({"op":"cacheStats"})[1]
            self.assertEqual((stats["leases"],stats["expiredLeases"]),(0,1))
        finally:
            host._stop()
        # A process limit so low that opening a second source drops the first: its key goes too, and does not count.
        saved=(module.SESSION_BYTES,module.MAX_SOURCES);module.SESSION_BYTES=1;module.MAX_SOURCES=2
        host=module.SessionHost()
        try:
            first=host.handle_views({"op":"openSource","graph":graph})[1]["source"]
            self.assertEqual(host.handle_views({"op":"openSource","graph":graph})[0],200)
            self.assertEqual(host.handle_views({"op":"views"})[1]["sources"],1,"the first was dropped by the process")
            self.assertNotIn(first,host.source_keys)
            self.assertEqual(host.handle_views({"op":"openSource","graph":graph})[0],200,"dropped keys do not hold the limit")
            self.assertEqual(host.handle_views({"op":"openSource","graph":graph})[0],200)
        finally:
            module.SESSION_BYTES,module.MAX_SOURCES=saved
            host._stop()
    def test_backend_sessions_over_the_byte_limit_are_dropped_least_recently_used_first(self):
        # A host of its own with a limit below two sessions: importing into the second drops the first.
        graph=json.loads((ROOT/"../../examples/fixtures/small.json").read_text())
        saved=module.SESSION_BYTES;module.SESSION_BYTES=1
        host=module.SessionHost()
        try:
            keys=[host.handle({"session":"open"})[1]["session"] for _ in range(2)]
            self.assertEqual(host.handle({"session":keys[0],"request":{"op":"import","graph":graph,"limit":100}})[0],200)
            status,second=host.handle({"session":keys[1],"request":{"op":"import","graph":graph,"limit":100}})
            self.assertEqual((status,second.get("evictedSessions")),(200,1))
            self.assertNotIn(keys[0],host.keys,"the host forgets the dropped key")
            self.assertEqual(host.handle({"session":keys[0],"request":{"op":"export"}}),(404,{"ok":False,"error":"Unknown session"}))
            self.assertEqual(host.handle({"session":keys[1],"request":{"op":"export"}})[0],200,"the one that ran stays")
        finally:
            module.SESSION_BYTES=saved
            host._stop()
    def frame(self,path,payload,data=b"",content_type=None,origin=None):
        """POST a frame (#600): (status, answer, bytes)."""
        headers={"Content-Type":content_type or module.FRAME_TYPE}
        if origin: headers["Origin"]=origin
        request=urllib.request.Request(self.url.replace("/api/op",path),module.frame_join(json.dumps(payload),data),headers)
        try:
            with urllib.request.urlopen(request,timeout=30) as response:
                text,out=module.frame_split(response.read())
                self.assertEqual(response.headers.get_content_type(),module.FRAME_TYPE)
                return response.status,json.loads(text),out
        except urllib.error.HTTPError as error:
            raw=error.read()
            try:
                text,out=module.frame_split(raw)
                return error.code,json.loads(text),out
            except ValueError:
                return error.code,json.loads(raw),b""
    def test_a_backend_session_exports_and_loads_a_snapshot_file_as_frames(self):
        graph=json.loads((ROOT/"../../examples/fixtures/small.json").read_text())
        key=self.session({"session":"open"})[1]["session"]
        self.assertEqual(self.session({"session":key,"request":{"op":"import","graph":graph,"limit":100}})[0],200)
        status,answer,file=self.frame("/api/session-frame",{"session":key,"request":{"op":"export","format":"binary"}})
        self.assertEqual((status,answer["ok"],answer["bytes"]),(200,True,True))
        self.assertGreater(len(file),64);self.assertEqual(file[:4],b"\x89ARQ")
        other=self.session({"session":"open"})[1]["session"]
        status,loaded,out=self.frame("/api/session-frame",{"session":other,"request":{"op":"load","bytes":True,"scene":False}},file)
        self.assertEqual((status,loaded["ok"],out),(200,True,b""))
        # The JSON path and the frame path hand out the same snapshot.
        want=self.session({"session":key,"request":{"op":"export"}})[1]
        got=self.session({"session":other,"request":{"op":"export"}})[1]
        self.assertEqual(got,want)
        # A damaged file is refused by name and the session is as it was.
        status,bad,_=self.frame("/api/session-frame",{"session":other,"request":{"op":"load","bytes":True,"scene":False}},file[:-9])
        self.assertEqual((status,bad["ok"],bad["error"]),(400,False,"badBinary"))
        self.assertEqual(self.session({"session":other,"request":{"op":"export"}})[1],want)
        # A buffer beside a request that takes none, and beside open and close, is refused by name.
        status,stray,_=self.frame("/api/session-frame",{"session":other,"request":{"op":"scene"}},file)
        self.assertEqual((status,stray["error"]),(400,"unexpectedBytes"))
        self.assertEqual(self.frame("/api/session-frame",{"session":"open"},file)[1]["error"],"unexpectedBytes")
        self.assertEqual(self.frame("/api/session-frame",{"session":other,"close":True},file)[1]["error"],"unexpectedBytes")
        # The allowlist and the keys are the JSON endpoint's.
        self.assertEqual(self.frame("/api/session-frame",{"session":other,"request":{"op":"rm -rf"}})[0],400)
        self.assertEqual(self.frame("/api/session-frame",{"session":"guessed","request":{"op":"export"}})[0],404)
        for k in (key,other):self.assertEqual(self.session({"session":k,"close":True})[0],200)
    def test_a_graph_file_imports_at_the_backend_as_the_json_import_does(self):
        graph=json.loads((ROOT/"../../examples/fixtures/small.json").read_text())
        key=self.session({"session":"open"})[1]["session"]
        status,answer,file=self.frame("/api/session-frame",{"session":key,"request":{"op":"export","format":"binary","graph":graph}})
        self.assertEqual((status,answer["ok"]),(200,True))
        self.session({"session":key,"close":True})
        want=self.request_json({"op":"import","graph":graph,"limit":100})
        status,got,out=self.frame("/api/frame",{"op":"import","bytes":True,"limit":100},file)
        self.assertEqual((status,got,out),(200,want,b""))
        status,cut,_=self.frame("/api/frame",{"op":"import","bytes":True,"limit":100},file[:-9])
        self.assertEqual((status,cut["error"]),(400,"badBinary"))
        status,stray,_=self.frame("/api/frame",{"op":"scene"},file)
        self.assertEqual((status,stray["error"]),(400,"unexpectedBytes"))
        self.assertEqual(self.frame("/api/frame",{"op":"shell"},file)[0],400)
        # A session's import of the same bytes gives the same answer as the JSON import's.
        key=self.session({"session":"open"})[1]["session"]
        status,imported,_=self.frame("/api/session-frame",{"session":key,"request":{"op":"import","bytes":True,"limit":100}},file)
        self.assertEqual(status,200)
        self.assertEqual(imported,self.session_import_json(graph))
        self.session({"session":key,"close":True})
    def test_a_graph_file_is_queried_in_place_at_the_backend(self):
        # #600 step 5 (provisional): `query` with `bytes: true` over the graph file beside the request (`/api/frame`), read in place,
        # with and without the id index `LKUP` (`export` with `lookup: true`), answers as the query on the imported graph does.
        graph=json.loads((ROOT/"../../examples/fixtures/small.json").read_text())
        key=self.session({"session":"open"})[1]["session"]
        plain=self.frame("/api/session-frame",{"session":key,"request":{"op":"export","format":"binary","graph":graph}})[2]
        indexed=self.frame("/api/session-frame",{"session":key,"request":{"op":"export","format":"binary","graph":graph,"lookup":True}})[2]
        self.session({"session":key,"close":True})
        self.assertGreater(len(indexed),len(plain))
        query="MATCH (a)-[r]->(b) RETURN a.id, r.id, b.id ORDER BY r.id"
        snapshot=self.request_json({"op":"import","graph":graph,"limit":100})["snapshot"]
        want=self.request_json({"op":"query","snapshot":snapshot,"query":query})
        if not want.get("ok") and "not built into" in want.get("error",""):
            self.skipTest("the layout command was built without the feature `query`")
        self.assertTrue(want["ok"],want)
        self.assertGreater(want["rowCount"],0)
        for file in (plain,indexed):
            status,got,out=self.frame("/api/frame",{"op":"query","bytes":True,"query":query},file)
            self.assertEqual((status,got,out),(200,want,b""))
        status,none,_=self.frame("/api/frame",{"op":"query","bytes":True,"query":"MATCH (n {id: 'no such id'}) RETURN n.id"},indexed)
        self.assertEqual((status,none["ok"],none["rowCount"]),(200,True,0))
        status,cut,_=self.frame("/api/frame",{"op":"query","bytes":True,"query":query},indexed[:-9])
        self.assertEqual((status,cut["error"]),(400,"badBinary"))
    def session_import_json(self,graph):
        key=self.session({"session":"open"})[1]["session"]
        answer=self.session({"session":key,"request":{"op":"import","graph":graph,"limit":100}})[1]
        self.session({"session":key,"close":True})
        return answer
    def test_a_backend_session_pages_rows_as_binary_files_and_ingests_them(self):
        # #600, ADR 0046 stage 3 (provisional): `exportRows` and `diffRows` with `format: "binary"` answer a page file (kind 5), and
        # `rowsToChange` with `bytes: true` reads the pages of a diff. The page is the JSON page, read back.
        graph=json.loads((ROOT/"../../examples/fixtures/small.json").read_text())
        key=self.session({"session":"open"})[1]["session"]
        self.assertEqual(self.session({"session":key,"request":{"op":"import","graph":graph,"limit":100}})[0],200)
        path="/api/session-frame"
        status,answer,page=self.frame(path,{"session":key,"request":{"op":"exportRows","limit":5,"format":"binary","contentKey":True}})
        self.assertEqual((status,answer["ok"],answer["bytes"],answer["rowCount"]),(200,True,True,5))
        self.assertEqual((page[:8],page[12]),(b"\x89ARQB\r\n\x1a",5))
        want=self.session({"session":key,"request":{"op":"exportRows","limit":5}})[1]
        self.assertEqual(answer["next"],want["next"])
        self.assertNotIn("rows",answer)
        # The pages of a diff against nothing are all adds; another session takes them as the rows of a change.
        status,diff,pages=self.frame(path,{"session":key,"request":{"op":"diffRows","limit":1000,"base":{"hashVersion":1,"rows":[]},"format":"binary","contentKey":True}})
        self.assertEqual((status,diff["ok"],diff["next"]),(200,True,None))
        other=self.session({"session":"open"})[1]["session"]
        self.assertEqual(self.session({"session":other,"request":{"op":"import","graph":{"nodes":[],"edges":[]},"limit":100}})[0],200)
        status,change,_=self.frame(path,{"session":other,"request":{"op":"rowsToChange","bytes":True}},pages)
        self.assertEqual((status,change["ok"]),(200,True))
        self.assertEqual(len(change["change"]["patch"]["nodes"]),len(graph["nodes"]))
        # A damaged page, and a page of an export where a diff is needed, are refused by name; nothing is stripped of its name.
        status,bad,_=self.frame(path,{"session":other,"request":{"op":"rowsToChange","bytes":True}},pages[:-9])
        self.assertEqual((status,bad["ok"],bad["error"]),(400,False,"badBinary"))
        status,wrong,_=self.frame(path,{"session":other,"request":{"op":"rowsToChange","bytes":True}},page)
        self.assertEqual((status,wrong["error"]),(400,"badBinary"))

    def test_frames_are_behind_the_same_checks_as_the_json_endpoints(self):
        for path in ("/api/frame","/api/session-frame"):
            with self.subTest(path=path):
                self.assertEqual(self.frame(path,{"op":"scene"},origin="https://example.org")[0],403)
                self.assertEqual(self.frame(path,{"op":"scene"},content_type="application/json")[0],415)
                # A body that is not a frame, an empty body and one over the limit.
                request=urllib.request.Request(self.url.replace("/api/op",path),b"xx",{"Content-Type":module.FRAME_TYPE})
                with self.assertRaises(urllib.error.HTTPError) as error:urllib.request.urlopen(request,timeout=10)
                self.assertEqual(error.exception.code,400)
                request=urllib.request.Request(self.url.replace("/api/op",path),b"",{"Content-Type":module.FRAME_TYPE})
                with self.assertRaises(urllib.error.HTTPError) as error:urllib.request.urlopen(request,timeout=10)
                self.assertEqual(error.exception.code,413)
                saved=module.MAX_BODY;module.MAX_BODY=16
                try:
                    self.assertEqual(self.frame(path,{"op":"scene","padding":"x"*64})[0],413)
                finally:
                    module.MAX_BODY=saved
        self.assertEqual(self.request_json({"op":"optionDefaults"})["ok"],True,"the JSON endpoint is unchanged")
    def test_cross_origin_is_rejected(self):
        with self.assertRaises(urllib.error.HTTPError) as error:self.request({"op":"refine"},"https://example.org")
        self.assertEqual(error.exception.code,403)
    def test_unsupported_operation(self):
        with self.assertRaises(urllib.error.HTTPError) as error:self.request({"op":"shell"})
        self.assertEqual(error.exception.code,400)

class StoreSidecarTest(unittest.TestCase):
    """Provisional (#837, ADR 0042): the opt-in store sidecar of the end-to-end example. A scope session at the backend takes its blocks
    from the store through `/api/store`; the answers must be those of `referenceBlocks` (the engine's own operation over the whole
    graph) for the same demands, and a backend started without the flag has no `/api/store`."""
    GRAPH=ROOT/"../../examples/fixtures/small.json"
    @classmethod
    def setUpClass(cls):
        import shutil
        if shutil.which(module.NODE) is None:raise unittest.SkipTest(f"store sidecar scenario: Node ({module.NODE}) not found")
        if not module.SIDECAR.exists():raise unittest.SkipTest(f"store sidecar scenario: {module.SIDECAR.name} is missing")
        module.STORE.enable(cls.GRAPH)
        if not module.STORE.available():raise unittest.SkipTest("store sidecar scenario: the sidecar is not available")
        cls.graph=json.loads(cls.GRAPH.read_text())
        cls.server=ThreadingHTTPServer(("127.0.0.1",0),module.Handler)
        cls.thread=threading.Thread(target=cls.server.serve_forever,daemon=True)
        cls.thread.start()
        cls.url=f"http://127.0.0.1:{cls.server.server_port}/api/op"
    @classmethod
    def tearDownClass(cls):
        if getattr(cls,"server",None):cls.server.shutdown();cls.server.server_close();cls.thread.join()
        module.STORE.stop();module.STORE.graph=None
    def request_json(self,payload):
        request=urllib.request.Request(self.url,json.dumps(payload).encode(),{"Content-Type":"application/json"})
        with urllib.request.urlopen(request,timeout=20) as response:return json.load(response)
    def session(self,payload):
        request=urllib.request.Request(self.url.replace("/api/op","/api/session"),json.dumps(payload).encode(),{"Content-Type":"application/json"})
        try:
            with urllib.request.urlopen(request,timeout=30) as response:return response.status,json.load(response)
        except urllib.error.HTTPError as error:return error.code,json.load(error)
    def store(self,payload):
        request=urllib.request.Request(self.url.replace("/api/op","/api/store"),json.dumps(payload).encode(),{"Content-Type":"application/json"})
        try:
            with urllib.request.urlopen(request,timeout=30) as response:return response.status,json.load(response)
        except urllib.error.HTTPError as error:return error.code,json.load(error)
    def drive(self,scope,blocks_of):
        """`openScope` in a backend session, its demand rounds answered by `blocks_of(demand, revision)`; returns (final answer, demands)."""
        status,opened=self.session({"session":"open"});key=opened["session"]
        blocks=[];demands=[];round=None
        try:
            for _ in range(10):
                request={"op":"openScope","open":True,"scope":scope,"revision":self.revision,"blocks":blocks}
                if round is not None:request["round"]=round
                status,answer=self.session({"session":key,"request":request})
                if answer.get("ok") or answer.get("error")!="demand":return answer,demands
                demands.append(answer["demand"]);round=answer["demand"]["round"]
                blocks=blocks+blocks_of(answer["demand"])
            self.fail("the scope never opened")
        finally:self.session({"session":key,"close":True})
    def test_the_store_answers_info_and_only_info_and_blocks(self):
        status,info=self.store({"op":"info"})
        self.assertEqual((status,info["ok"],info["nodes"],info["edges"],info["resolvedEdges"]),(200,True,len(self.graph["nodes"]),len(self.graph["edges"]),len([e for e in self.graph["edges"] if e.get("target")])))
        self.assertIsInstance(info["revision"],int)
        status,refused=self.store({"op":"rm -rf"})
        self.assertEqual(status,400)
        status,refused=self.store({"op":"blocks","demands":"no","revision":info["revision"]})
        self.assertFalse(refused["ok"])
    def test_blocks_through_the_store_equal_referenceBlocks_and_open_the_same_scope(self):
        self.revision=self.store({"op":"info"})[1]["revision"]
        def from_store(demand):
            status,answer=self.store({"op":"blocks","demands":demand["blocks"],"revision":self.revision})
            self.assertEqual((status,answer["ok"]),(200,True),answer);return answer["blocks"]
        def from_graph(demand):
            return self.request_json({"op":"referenceBlocks","graph":self.graph,"revision":self.revision,"demands":demand["blocks"]})["blocks"]
        for scope in [{"kind":"neighbourhood","anchors":["a"],"hops":1},{"kind":"neighbourhood","anchors":["b"],"hops":2},{"kind":"subtree","root":"root"}]:
            with self.subTest(scope=scope):
                stored,stored_demands=self.drive(scope,from_store)
                reference,reference_demands=self.drive(scope,from_graph)
                self.assertTrue(stored["ok"],stored)
                self.assertEqual(stored_demands,reference_demands,"the engine asks the same of both")
                # The order of the edges in a block is the store's (by id) and the graph's; everything else is compared as it is.
                same=lambda blocks:[{**b,"edges":sorted(b.get("edges",[]),key=lambda e:e["id"])} for b in blocks]
                for demand in stored_demands:self.assertEqual(same(from_store(demand)),same(from_graph(demand)),"the same blocks, demand by demand")
                self.assertEqual(stored,reference,"the same scope")
    def test_a_stale_revision_is_refused_by_the_store(self):
        revision=self.store({"op":"info"})[1]["revision"]
        status,answer=self.store({"op":"blocks","demands":[{"on":"adjacency","ids":["a"]}],"revision":revision+1})
        self.assertEqual((status,answer["ok"],answer["error"],answer["storeRevision"]),(400,False,"stale",revision))
    def test_without_the_flag_there_is_no_store(self):
        graph,module.STORE.graph=module.STORE.graph,None
        try:
            self.assertEqual(self.store({"op":"info"}),(404,{"ok":False,"error":"No store"}))
            self.assertEqual(self.store({"op":"blocks","demands":[],"revision":1})[0],404)
        finally:module.STORE.graph=graph
    def test_the_store_is_behind_the_same_checks_as_the_other_endpoints(self):
        request=urllib.request.Request(self.url.replace("/api/op","/api/store"),b'{"op":"info"}',{"Content-Type":"application/json","Origin":"http://evil.example"})
        with self.assertRaises(urllib.error.HTTPError) as refused:urllib.request.urlopen(request,timeout=10)
        self.assertEqual(refused.exception.code,403)

if __name__=='__main__':unittest.main()
