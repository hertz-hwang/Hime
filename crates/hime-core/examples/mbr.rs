// Offline MBR (minimum Bayes risk) experiment over a candidate dump:
// "gold\ttext|score|seg\t..." per line. Compares top-1 CER with the
// risk-minimizing pick under a softmax temperature over the candidate scores.
use std::io::BufRead;

fn ed(a: &[char], b: &[char]) -> usize {
    let (la, lb) = (a.len(), b.len());
    if la == 0 {
        return lb;
    }
    if lb == 0 {
        return la;
    }
    let mut prev: Vec<usize> = (0..=lb).collect();
    let mut cur = vec![0usize; lb + 1];
    for i in 1..=la {
        cur[0] = i;
        for j in 1..=lb {
            let sub = prev[j - 1] + usize::from(a[i - 1] != b[j - 1]);
            cur[j] = sub.min(prev[j] + 1).min(cur[j - 1] + 1);
        }
        std::mem::swap(&mut prev, &mut cur);
    }
    prev[lb]
}

fn main() {
    let path = std::env::args().nth(1).unwrap_or_else(|| "/tmp/evalcands.tsv".into());
    let k: usize = std::env::args().nth(2).and_then(|s| s.parse().ok()).unwrap_or(10);
    let temps: Vec<f64> = std::env::args()
        .nth(3)
        .map(|s| s.split(',').filter_map(|t| t.parse().ok()).collect())
        .unwrap_or_else(|| vec![2.0, 5.0, 10.0, 20.0, 50.0]);
    let file = std::fs::File::open(&path).unwrap();
    let mut n = 0usize;
    let mut gold_tot = 0usize;
    let mut base_ed = 0usize;
    let mut mbr_ed = vec![0usize; temps.len()];
    let mut swapped = vec![0usize; temps.len()];
    let mut oracle_ed = 0usize;
    for line in std::io::BufReader::new(file).lines() {
        let line = line.unwrap();
        let mut fields = line.split('\t');
        let Some(gold) = fields.next() else { continue };
        let mut texts: Vec<Vec<char>> = Vec::new();
        let mut scores: Vec<f64> = Vec::new();
        for field in fields {
            let mut parts = field.split('|');
            let Some(text) = parts.next() else { continue };
            let Some(score) = parts.next().and_then(|s| s.parse::<f64>().ok()) else { continue };
            texts.push(text.chars().collect());
            scores.push(score);
            if texts.len() >= k {
                break;
            }
        }
        if texts.is_empty() {
            continue;
        }
        let gold: Vec<char> = gold.chars().collect();
        n += 1;
        gold_tot += gold.len();
        base_ed += ed(&texts[0], &gold);
        oracle_ed += texts.iter().map(|t| ed(t, &gold)).min().unwrap();
        // Pairwise risk matrix.
        let m = texts.len();
        let mut dist = vec![0usize; m * m];
        for i in 0..m {
            for j in (i + 1)..m {
                let d = ed(&texts[i], &texts[j]);
                dist[i * m + j] = d;
                dist[j * m + i] = d;
            }
        }
        for (t_index, &temp) in temps.iter().enumerate() {
            let max = scores.iter().cloned().fold(f64::NEG_INFINITY, f64::max);
            let mut z = 0.0f64;
            let post: Vec<f64> = scores
                .iter()
                .map(|s| {
                    let p = ((s - max) / temp).exp();
                    z += p;
                    p
                })
                .collect();
            let mut best = (f64::INFINITY, 0usize);
            for i in 0..m {
                let risk: f64 = (0..m).map(|j| post[j] / z * dist[i * m + j] as f64).sum();
                if risk < best.0 {
                    best = (risk, i);
                }
            }
            if best.1 != 0 {
                swapped[t_index] += 1;
            }
            mbr_ed[t_index] += ed(&texts[best.1], &gold);
        }
    }
    let pct = |x: usize| x as f64 / gold_tot as f64 * 100.0;
    println!("n {n} gold_chars {gold_tot}");
    println!("top1      CER {:.3}%", pct(base_ed));
    println!("oracle@{k} CER {:.3}%", pct(oracle_ed));
    for (i, &temp) in temps.iter().enumerate() {
        println!(
            "MBR T={temp:<5} CER {:.3}% ({:+.1}% rel)  swapped {:.1}%",
            pct(mbr_ed[i]),
            (pct(mbr_ed[i]) - pct(base_ed)) / pct(base_ed) * 100.0,
            swapped[i] as f64 / n as f64 * 100.0
        );
    }
}
