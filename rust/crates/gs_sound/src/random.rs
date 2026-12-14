//! .NET's System.Random with a seed (Knuth's subtractive generator), exactly as .NET Framework 4.x has it,
//! so the synthesized noise and the ambient music come out sample for sample the same as in version 2.

const MBIG: i32 = i32::MAX;
const MSEED: i32 = 161803398;

#[derive(Clone, Debug)]
pub struct DotNetRandom {
    inext: usize,
    inextp: usize,
    seed_array: [i32; 56],
}

impl DotNetRandom {
    /// `new Random(seed)`
    pub fn new(seed: i32) -> Self {
        let mut sa = [0i32; 56];
        let subtraction = if seed == i32::MIN { i32::MAX } else { seed.wrapping_abs() };
        let mut mj = MSEED.wrapping_sub(subtraction);
        sa[55] = mj;
        let mut mk: i32 = 1;
        for i in 1..55 {
            let ii = (21 * i) % 55;
            sa[ii] = mk;
            mk = mj.wrapping_sub(mk);
            if mk < 0 {
                mk = mk.wrapping_add(MBIG);
            }
            mj = sa[ii];
        }
        for _ in 1..5 {
            for i in 1..56 {
                sa[i] = sa[i].wrapping_sub(sa[1 + (i + 30) % 55]);
                if sa[i] < 0 {
                    sa[i] = sa[i].wrapping_add(MBIG);
                }
            }
        }
        DotNetRandom { inext: 0, inextp: 21, seed_array: sa }
    }

    fn internal_sample(&mut self) -> i32 {
        let mut loc_inext = self.inext + 1;
        if loc_inext >= 56 {
            loc_inext = 1;
        }
        let mut loc_inextp = self.inextp + 1;
        if loc_inextp >= 56 {
            loc_inextp = 1;
        }
        let mut ret = self.seed_array[loc_inext].wrapping_sub(self.seed_array[loc_inextp]);
        if ret == MBIG {
            ret -= 1;
        }
        if ret < 0 {
            ret = ret.wrapping_add(MBIG);
        }
        self.seed_array[loc_inext] = ret;
        self.inext = loc_inext;
        self.inextp = loc_inextp;
        ret
    }

    fn sample(&mut self) -> f64 {
        self.internal_sample() as f64 * (1.0 / MBIG as f64)
    }

    /// `Next()`: 0 ..= int.MaxValue - 1
    #[allow(clippy::should_implement_trait)]
    pub fn next(&mut self) -> i32 {
        self.internal_sample()
    }

    /// `Next(maxValue)`: 0 .. maxValue (0 for maxValue <= 0; .NET throws for a negative one)
    pub fn next_max(&mut self, max_value: i32) -> i32 {
        if max_value <= 0 {
            // .NET throws for a negative max; GameShelf never passes one
            let _ = self.sample();
            return 0;
        }
        (self.sample() * max_value as f64) as i32
    }

    /// `NextDouble()`: 0.0 .. 1.0
    pub fn next_double(&mut self) -> f64 {
        self.sample()
    }
}

#[cfg(test)]
#[allow(clippy::excessive_precision)]
mod tests {
    use super::*;

    // Values printed by .NET Framework 4.8 (Windows PowerShell 5.1: New-Object System.Random <seed>).
    #[test]
    fn matches_dotnet() {
        let mut r = DotNetRandom::new(7);
        let want = [0.38322046929189024, 0.87125568272138743, 0.66093862273774051, 0.052261705534654534, 0.36643333237917786];
        for w in want {
            assert_eq!(r.next_double().to_bits(), f64::to_bits(w));
        }
        let mut r = DotNetRandom::new(11);
        let got: Vec<i32> = (0..5).map(|_| r.next_max(6)).collect();
        assert_eq!(got, vec![2, 0, 2, 5, 1]);
        let mut r = DotNetRandom::new(0);
        assert_eq!([r.next(), r.next(), r.next()], [1559595546, 1755192844, 1649316166]);
    }
}
