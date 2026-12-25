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
if __name__=="__main__":unittest.main()
