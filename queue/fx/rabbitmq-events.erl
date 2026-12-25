%% What another client of the broker does while the worker runs.
{ok, C} = amqp_connection:start({amqp_params_direct, none, none, <<"/">>, node(), none, []}),
{ok, Ch} = amqp_connection:open_channel(C),
Declare = fun(Name, Exclusive) ->
    amqp_channel:call(Ch, {'queue.declare', 0, Name, false, not Exclusive, Exclusive, false, false, []})
end,
%% Queues that only their own connection may use.
Declare(<<"iii.fx.mine.queue">>, true),
Declare(<<"iii.fx.mine.dlq">>, true),
%% Jobs for a subscriber with counts of attempts in other widths.
Publish = fun(Key, Headers, Body) ->
    Properties = {'P_basic', <<"application/json">>, undefined, Headers, 2, undefined, undefined, undefined,
                  undefined, undefined, undefined, undefined, undefined, undefined, undefined},
    amqp_channel:cast(Ch, {'basic.publish', 0, <<>>, Key, false, false}, {amqp_msg, Properties, Body})
end,
Job = fun(N, Most) ->
    iolist_to_binary(["{\"id\":\"b-", integer_to_list(N), "\",\"topic\":\"fx.busy\",\"data\":{\"n\":", integer_to_list(N),
                      "},\"attempts_made\":0,\"max_attempts\":", integer_to_list(Most), ",\"created_at\":1750000000000}"])
end,
Busy = <<"iii.fx.busy.@a.queue">>,
Declare(Busy, false),
[Publish(Busy, [{<<"x-iii-attempts">>, Type, 0}], Job(N, 9)) || {N, Type} <- [{1, short}, {2, unsignedshort}, {3, signedint}, {4, long}]],
[Publish(Busy, [], Job(N, 1)) || N <- [5, 6]],
%% Somebody deletes the dead-letter queue of a subscriber.
Lost = fun(Again, Name) ->
    case rabbit_amqqueue:lookup(rabbit_misc:r(<<"/">>, queue, Name)) of
        {ok, _} -> amqp_channel:call(Ch, {'queue.delete', 0, Name, false, false, false});
        _ -> timer:sleep(20), Again(Again, Name)
    end
end,
spawn(fun() -> Lost(Lost, <<"iii.fx.vanish.@a.dlq">>) end),
ok.
