import unittest
import importlib.util
import json
import pathlib
import unittest
ROOT=pathlib.Path(__file__).resolve().parents[1]
spec=importlib.util.spec_from_file_location("import_plan",ROOT/"scripts"/"import_plan.py")
mod=importlib.util.module_from_spec(spec); spec.loader.exec_module(mod)
class PlanTests(unittest.TestCase):
    def setUp(self):
        self.plan=json.loads((ROOT/"examples"/"plan.json").read_text())
    def test_topological(self):
        self.plan["tasks"].reverse()
        seen=set()
        for t in mod.ordered_tasks(self.plan):
            self.assertLessEqual(set(t.get("depends_on",[])),seen);seen.add(t["key"])
        self.assertEqual(len(seen),4)
    def test_cycle(self):
        self.plan["tasks"][0]["depends_on"]=["integration"]
        with self.assertRaisesRegex(ValueError,"cycle"):mod.ordered_tasks(self.plan)
    def test_unknown_dependency(self):
        self.plan["tasks"][0]["depends_on"]=["absent"]
        with self.assertRaisesRegex(ValueError,"unknown dependencies"):mod.ordered_tasks(self.plan)
    def test_duplicate(self):
        self.plan["tasks"].append(self.plan["tasks"][0])
        with self.assertRaisesRegex(ValueError,"Duplicate"):mod.ordered_tasks(self.plan)

class DiscoveryPlanTests(unittest.TestCase):
    @unittest.skipUnless((ROOT.parent/"agent-security-control-plane"/"discovery-plan.v1.json").exists(), "Runwrit pack not present")
    def test_discovery_graph(self):
        path=ROOT.parent/"agent-security-control-plane"/"discovery-plan.v1.json"
        plan=json.loads(path.read_text())
        tasks=mod.ordered_tasks(plan)
        mod.validate_inputs(tasks,path.parent)
        self.assertEqual(tasks[0]["key"],"scope")
        self.assertEqual(tasks[-1]["key"],"decision")
        self.assertEqual(tasks[-1]["resource"],"human")
        self.assertIn("Out Of Scope",mod.task_objective(tasks[-1]))
        self.assertTrue(all(t["role"]!="implementer" for t in tasks))
    def test_invalid_metadata(self):
        task=dict(key="a",title="A",role="researcher",objective="Read",acceptance="Report")
        with self.assertRaisesRegex(ValueError,"inputs"):
            mod.ordered_tasks(dict(schema_version=1,tasks=[task]))
    def test_inputs_cannot_escape(self):
        with self.assertRaisesRegex(ValueError,"outside"):
            mod.validate_inputs([dict(key="x",inputs=["../README.md"])],ROOT)

if __name__=="__main__":unittest.main()
