"""Independent exhaustive oracle; test data only, never linked by solver code."""
import itertools,json,pathlib
cases=[]
for seed in range(4):
 families=[[[1+(i+seed)%3,0],[0,1+(2*i+seed)%4],[2,2]] for i in range(5)]
 outcomes=[]
 for assignment in itertools.product(range(4),repeat=5):
  load=[0,0];count=0
  for i,a in enumerate(assignment):
   if a:
    count+=1
    for d in range(2):load[d]+=families[i][a-1][d]
  outcomes.append((load,count))
 answers=[[a,b,max(n for load,n in outcomes if load[0]<=a and load[1]<=b)] for a in range(10) for b in range(10)]
 cases.append(dict(families=families,answers=answers))
pathlib.Path(__file__).with_suffix('.json').write_text(json.dumps(cases,separators=(',',':'))+'\n')
