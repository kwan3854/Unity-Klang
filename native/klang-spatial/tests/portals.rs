use klang_spatial::propagation::portals::*;

fn door(a: u8, b: u8, x: f32, z: f32) -> Door {
    Door {
        rooms: [a, b],
        center: [x, 0., z],
        right: [1., 0., 0.],
        up: [0., 1., 0.],
        half_width: 0.8,
        half_height: 1.2,
        openness: 1.,
        loss_db: [15., 24., 33.],
    }
}
const ONE: Route = Route {
    count: 1,
    doors: [0; 4],
};

#[test]
fn closed_is_an_edge_and_two_distinct_endings_win() {
    let mut doors = [
        door(0, 1, 0., 1.),
        door(1, 2, 0., 2.),
        door(0, 2, 3., 2.),
        door(2, 3, 0., 3.),
        door(3, 4, 0., 4.),
        door(4, 5, 0., 5.),
        door(5, 6, 0., 6.),
    ];
    doors[0].openness = 0.;
    let s = Search::new(&doors, 0, [0.; 3]);
    let [a, b] = s.routes(2, [0., 0., 3.]);
    assert_eq!(
        a,
        Route {
            doors: [0, 1, 0, 0],
            count: 2
        }
    );
    assert_eq!(
        b,
        Route {
            doors: [2, 0, 0, 0],
            count: 1
        }
    );
    assert_eq!(s.routes(2, [4., 0., 3.]), [b, a]);
    assert_eq!(s.routes(5, [0., 0., 6.])[0].count, 4);
    assert_eq!(s.routes(6, [0., 0., 7.])[0].count, 0);
    let ray = a.solve(&doors, [0.; 3], [0., 0., 3.]);
    assert!((-10. * ray.power[3].log10() - 24.).abs() < 0.001);
    assert_eq!(
        Search::new(&doors, 2, [0., 0., 3.]).routes(0, [0.; 3])[0].doors,
        [1, 0, 0, 0]
    );
}

#[test]
fn exact_plane_turn_back_host_lag_and_teleport() {
    let mut t = Traveller::default();
    let mut doors = [door(0, 1, 0., 0.)];
    for (z, host, room) in [
        (-0.01, 0, 0),
        (0., 0, 1),
        (0., 0, 1),
        (-0.01, 0, 0),
        (0., 0, 1),
        (0.01, 0, 1),
        (0.2, 1, 1),
        (-0.1, 1, 0),
        (-0.2, 0, 0),
        (-0.7, 0, 0),
        (0.7, 0, 1),
        (1., 0, 1),
        (4., 0, 0),
    ] {
        t.name(host);
        t.advance([0., 0., z], &doors);
        assert_eq!(t.room, room, "z={z}");
    }
    doors[0].openness = 0.;
    t.advance([0., 0., 0.1], &doors);
    t.advance([0., 0., -0.1], &doors);
    assert_eq!(t.room, 0);
    doors[0].openness = 0.25;
    t.advance([0.7, 0., 0.1], &doors);
    assert_eq!(t.room, 0);
}

#[test]
fn illuminated_and_shadow_detours_and_door_plane_blending() {
    assert_eq!(diffraction(-0.1916), 1.);
    assert!((diffraction(0.) - 0.31622776).abs() < 1e-6);
    assert!(diffraction(-0.1) > diffraction(0.) && diffraction(0.) > diffraction(0.1));
    assert!((-10. * diffraction(16.).log10() - 25.).abs() < 1e-5);
    let doors = [door(0, 1, 0., 0.)];
    let across = |x| ONE.solve(&doors, [x, 0., -2.], [x, 0., 2.]);
    assert_eq!(across(0.).power, [1.; 7]);
    let delta = 2. * (4.04f32.sqrt() - 2.);
    assert!((across(0.6).power[0] - diffraction(-250. * delta / 343.)).abs() < 1e-5);
    assert!((across(1.).power[0] - diffraction(250. * delta / 343.)).abs() < 1e-5);
    let p = [0.4, 0., 0.];
    let source = [2., 0., 2.];
    let ray = ONE.solve(&doors, p, source);
    assert_eq!(ray.power, [1.; 7]);
    assert!(distance(ray.apparent(p), source) < 1e-5);
    assert_eq!(
        ONE.solve(&doors, [0., 0., 1.], [1., 0., 1.]).points[0],
        [0.5, 0., 0.]
    );
}

fn random(seed: &mut u32) -> f32 {
    *seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
    (*seed >> 8) as f32 / 16_777_216.
}

#[test]
fn n12_1_four_hundred_walks_each_past_and_through() {
    let mut seed = 7531;
    for through in [false, true] {
        let mut worst = [0f32; 3];
        for i in 0..400 {
            let doors = [
                door(0, 1, 0., 0.),
                door(1, 2, random(&mut seed) * 1.5 - 0.75, 3.),
            ];
            let room = 1 + (i % 2) as u8;
            let source = [
                random(&mut seed) * 3. - 1.5,
                random(&mut seed) - 0.5,
                4.5 + random(&mut seed) * 2.,
            ];
            let x = random(&mut seed) * 1.1 - 0.55;
            let y = random(&mut seed) - 0.5;
            let z = -0.6 - random(&mut seed) * 1.4;
            let lag = 0.2 * random(&mut seed);
            let mut last: Option<Ray> = None;
            let mut listener = Traveller::default();
            for step in -200..=200 {
                let s = step as f32 * 0.01;
                let p = if through { [x, y, s] } else { [s, y, z] };
                listener.name(u8::from(p[2] >= lag));
                listener.advance(p, &doors);
                let route = Search::new(&doors, listener.room, p).routes(room, source)[0];
                let ray = route.solve(&doors, p, source);
                if let Some(prev) = last {
                    for j in [0, 3, 6] {
                        worst[0] = worst[0].max(10. * (ray.power[j] / prev.power[j]).log10().abs());
                    }
                    worst[1] = worst[1].max(
                        2. * (distance(ray.direction, prev.direction) * 0.5)
                            .asin()
                            .to_degrees(),
                    );
                    worst[2] = worst[2].max((ray.length - prev.length).abs() * 1000.);
                }
                last = Some(ray);
            }
        }
        println!("N12.1 through={through} 400 walks maxima [dB, deg, mm] {worst:?}");
        assert!(worst[0] <= 2.5 && worst[1] <= 4. && worst[2] <= 10.5);
    }
}

#[test]
fn n12_2_filter_fit() {
    let mut worst = [0f32; 3];
    let mut where_at = [[0.; 3]; 3];
    for delta in (-500..100)
        .map(|i| i as f32 * 0.0001)
        .chain((1..=800).map(|i| i as f32 * 0.01))
    {
        for o in [0., 0.25, 0.5, 0.75, 1.] {
            let goal = edge_power(delta, o, 1., [15., 24., 33.]);
            for edges in 1..=if o == 1. { 2 } else { 1 } {
                let model = fit(goal.map(|x| x.powi(edges)));
                let k = if o < 1. { 2 } else { edges as usize - 1 };
                for step in 0..=200 {
                    let f = 100. * 10f32.powf(step as f32 / 100.);
                    let leak = 10f32.powf(-0.1 * (24. + 3. * (f / 1000.).log2()));
                    let p = o * diffraction(2. * delta * f / 343.) + (1. - o) * leak;
                    let error = 10. * (model.power(f) / p.powi(edges)).log10().abs();
                    if error > worst[k] {
                        worst[k] = error;
                        where_at[k] = [delta, o, f];
                    }
                }
            }
        }
    }
    println!("N12.2 max dB [one, two, leak] {worst:?} at {where_at:?}");
    assert!(worst[0] <= 3. && worst[1] <= 4.5 && worst[2] <= 3.);
}

#[test]
fn n12_3_random_grids() {
    let mut seed = 997;
    let mut worst = 0f32;
    for _ in 0..400 {
        let mut grid = Vec::new();
        for i in 0..36 {
            let x = 4. * (i % 6) as f32;
            let z = 4. * (i / 6) as f32;
            if i % 6 != 5 {
                let mut side = door(i, i + 1, x + 2., z + random(&mut seed) * 2. - 1.);
                side.right = [0., 0., 1.];
                grid.push(side);
            }
            if i < 30 {
                grid.push(door(i, i + 6, x + random(&mut seed) * 2. - 1., z + 2.));
            }
        }
        let start = [8., 0., 8.];
        let s = Search::new(&grid, 14, start);
        for i in 0..36 {
            let end = [4. * (i % 6) as f32, 0., 4. * (i / 6) as f32];
            for route in s.routes(i, end) {
                let diff = route.solve(&grid, start, end).length
                    - route.sweeps(&grid, start, end, 400).length;
                worst = worst.max(diff);
            }
        }
    }
    println!("N12.3 400 grids, excess {} mm", worst * 1000.);
    assert!(worst <= 0.01);
}
